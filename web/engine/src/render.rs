//! The engine's wgpu renderer in the browser. It compiles crates/gay-render/src/draw/,
//! crates/gay-render/src/gpu/ and crates/gay-render/src/fonts.rs unchanged and draws the same view commands,
//! shaders included, on WebGPU or (failing that) WebGL2.
//!
//! The page owns asset loading: the renderer asks for `assets/<file>` with
//! `take_wanted()`, the page fetches it and hands it over with `add_file()`
//! (or `add_missing()`), then draws again.

use crate::{draw, fonts, gpu, node, packed, shaping};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use crate::profiling::FrameHistory;
use gay_ys_host::overlay::Shown;
use wasm_bindgen::prelude::*;

/// Files the page has fetched (None: it does not exist) and files the
/// renderer asked for that the page has not delivered yet.
#[derive(Default)]
struct Files {
    have: HashMap<String, Option<Vec<u8>>>,
    wanted: BTreeSet<String>,
}

#[derive(Clone, Default)]
struct WebAssets(Rc<RefCell<Files>>);

impl gpu::Assets for WebAssets {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let mut f = self.0.borrow_mut();
        match f.have.get(file) {
            Some(Some(bytes)) => Ok(Some(bytes.clone())),
            Some(None) => Err(format!("assets/{file}: not found")),
            None => {
                f.wanted.insert(file.to_string());
                Ok(None)
            }
        }
    }
}

/// A font file's metrics per 1px em (crates/gay-render/src/fonts.rs `metrics`), as JSON
/// text: what the page hands the prelude as `engine-fonts`, the same numbers
/// the desktop gives it.
#[wasm_bindgen(js_name = fontMetrics)]
pub fn font_metrics(bytes: Vec<u8>) -> Result<String, JsError> {
    let font = crate::load::load::<crate::load_media::Font>(bytes).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(fonts::metrics(&font.0).to_string())
}

/// Register a font file for shaping (crates/gay-render/src/shaping.rs) and
/// return its id: a hash of the bytes, so the same file is one font however
/// many games ask. The page puts it into the font's metrics as `"shaper"`
/// (beside `fontMetrics`), and `text-width` and `text-wrap` shape with it,
/// as the renderer does when text is drawn.
#[wasm_bindgen(js_name = registerShaper)]
pub fn register_shaper(bytes: Vec<u8>) -> Result<String, JsError> {
    shaping::register(bytes).map(|f| f.id()).map_err(|e| JsError::new(&e))
}

/// A packed view's commands (crates/gay-render/src/packed.rs) as the JSON text of a list,
/// for the page's code that reads a view (hosted games' viewports).
#[wasm_bindgen(js_name = unpackView)]
pub fn unpack_view(bytes: &[u8]) -> String {
    Value::Array(packed::commands(bytes).map(|c| node::Node::to_json(c)).collect()).to_string()
}

#[wasm_bindgen]
pub struct Renderer {
    gpu: gpu::Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    files: WebAssets,
    backend: String,
    adapter: String,
    software: bool,
    /// `capture()` was called: the next frame is also drawn offscreen and
    /// copied into a buffer for `takePixels()`.
    capture: bool,
    captured: Option<Copied>,
    /// Draw into a texture of our own instead of the canvas (`setOffscreen`).
    offscreen: Option<wgpu::Texture>,
    /// Why the device was lost, once it has been (see `lost`).
    lost: Arc<Mutex<Option<String>>>,
    /// How the canvas may blend with the page (`setTransparent`).
    alpha_modes: Vec<wgpu::CompositeAlphaMode>,
}

/// A frame's copy on its way out of the GPU, and the device to poll for it.
type Copied = (gpu::CanvasCopy, wgpu::Device);

/// Wait until a copy's buffer is mapped. WebGPU maps on its own; WebGL2
/// maps when polled after the GPU is done, so poll until the callback ran.
async fn mapped((copy, device): &Copied) -> Result<(), String> {
    let done = Rc::new(RefCell::new(None::<Result<(), String>>));
    let set = done.clone();
    copy.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        *set.borrow_mut() = Some(r.map_err(|e| e.to_string()));
    });
    for _ in 0..READBACK_POLLS {
        let _ = device.poll(wgpu::PollType::Poll);
        if done.borrow().is_some() {
            break;
        }
        sleep_ms(10).await;
    }
    let done = done.borrow_mut().take();
    done.unwrap_or_else(|| Err("the GPU never finished the copy".into()))
}

/// Create a renderer on `canvas`: on WebGPU when `allow_webgpu` is set and
/// the browser has it, else on WebGL2. `offscreen` draws into a texture
/// instead of the canvas from the start (`setOffscreen`). On WebGPU it
/// shows two frames first and rejects, saying why, if that loses the device
/// (a broken driver; the container's Chromium does it every time): the
/// canvas is then spent, and the page tries WebGL2 on a fresh one.
#[wasm_bindgen(js_name = createRenderer)]
pub async fn create_renderer(canvas: web_sys::HtmlCanvasElement, allow_webgpu: bool, offscreen: bool) -> Result<Renderer, JsValue> {
    // Panics (wgpu validation errors among them) go to the console, not just "unreachable".
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
    let err = |e: &dyn std::fmt::Display| JsValue::from_str(&e.to_string());
    let (w, h) = (canvas.width().max(1), canvas.height().max(1));
    // A canvas keeps the first kind of context it gets, so WebGPU and WebGL2
    // can't both be tried on it: check for WebGPU support up front.
    let backends = if allow_webgpu && wgpu::util::is_browser_webgpu_supported().await {
        wgpu::Backends::BROWSER_WEBGPU
    } else {
        wgpu::Backends::GL
    };
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    // A WebGL fence can't signal before the page's task ends, so without
    // this nothing a frame submitted is freed until the frame is over, and a
    // frame of many passes (a street repainting fifty canvases) held over
    // 1 GB of wgpu's command buffers and their trackers.
    desc.backend_options.gl.fence_behavior = wgpu::GlFenceBehavior::AutoFinish;
    let instance = wgpu::Instance::new(desc);
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
        .map_err(|e| err(&e))?;
    // Shaders write linear colour, so draw through an sRGB view of the
    // canvas (WebGPU canvases only come in non-sRGB formats).
    let probe = instance
        .request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() })
        .await
        .map_err(|e| err(&e))?;
    let caps = surface.get_capabilities(&probe);
    let alpha_modes = caps.alpha_modes.clone();
    drop(probe);
    let base = caps
        .formats
        .iter()
        .copied()
        .find(|f| matches!(f.remove_srgb_suffix(), wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
        .ok_or_else(|| err(&format!("the canvas offers no 8-bit format: {:?}", caps.formats)))?;
    let view_format = base.add_srgb_suffix();
    let files = WebAssets::default();
    let (gpu, adapter) = gpu::Gpu::new(&instance, Some(&surface), Some(view_format), files.clone())
        .await
        .map_err(|e| err(&format!("{e:#}")))?;
    let mut config = surface
        .get_default_config(&adapter, w, h)
        .ok_or_else(|| err(&"the canvas can't be drawn on by this adapter"))?;
    config.format = base;
    config.view_formats = if base == view_format { vec![] } else { vec![view_format] };
    let lost = Arc::new(Mutex::new(None));
    let set = lost.clone();
    gpu.device.set_device_lost_callback(move |reason, message| {
        if let Ok(mut l) = set.lock() {
            *l = Some(if message.is_empty() { format!("{reason:?}") } else { message });
        }
    });
    let mut r = Renderer {
        gpu,
        surface,
        config,
        files,
        backend: format!("{:?}", adapter.get_info().backend),
        adapter: adapter.get_info().name,
        // SwiftShader and other CPU rasterisers (no GPU, or a blocked one).
        software: gpu::software_adapter(&adapter.get_info()),
        capture: false,
        captured: None,
        offscreen: None,
        lost,
        alpha_modes,
    };
    r.surface.configure(&r.gpu.device, &r.config);
    if offscreen {
        r.set_offscreen(true);
    } else if r.backend == "BrowserWebGpu" {
        // Check after each frame: drawing on a lost device panics.
        for _ in 0..2 {
            r.draw(&Vec::<Value>::new(), w, h, w, h, "null", 0.0, None)?;
            sleep_ms(50).await;
            if let Some(why) = r.lost() {
                return Err(JsValue::from_str(&format!("the device was lost on its first frames ({why})")));
            }
        }
    }
    Ok(r)
}

#[wasm_bindgen]
impl Renderer {
    /// Why the GPU device was lost (the browser's message), or undefined
    /// while it works. Nothing draws after that; the page says so.
    #[wasm_bindgen(getter)]
    pub fn lost(&self) -> Option<String> {
        self.lost.lock().ok().and_then(|l| l.clone())
    }

    /// "BrowserWebGpu" or "Gl".
    #[wasm_bindgen(getter)]
    pub fn backend(&self) -> String {
        self.backend.clone()
    }

    /// The adapter's name, as the browser reports it.
    #[wasm_bindgen(getter)]
    pub fn adapter(&self) -> String {
        self.adapter.clone()
    }

    /// True when the browser draws on the CPU (SwiftShader, llvmpipe), where
    /// every extra pixel costs frame rate.
    #[wasm_bindgen(getter)]
    pub fn software(&self) -> bool {
        self.software
    }

    /// Whether frames are timed on the GPU (timestamp queries: WebGPU with
    /// the timestamp-query feature; never WebGL2).
    #[wasm_bindgen(getter, js_name = gpuTiming)]
    pub fn gpu_timing(&self) -> bool {
        self.gpu.gpu_timing()
    }

    /// GPU milliseconds of the latest frame whose timings came back (a frame
    /// or two late); undefined before that or without `gpuTiming`.
    #[wasm_bindgen(getter, js_name = gpuMs)]
    pub fn gpu_ms(&self) -> Option<f64> {
        self.gpu.gpu_ms()
    }

    /// Build pipelines for the game's `defshader` table (JSON). Returns one
    /// message per shader that failed; those draw with the plain shader.
    #[wasm_bindgen(js_name = setShaders)]
    pub fn set_shaders(&mut self, json: &str) -> Vec<String> {
        let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        self.gpu.set_shaders(&v)
    }

    /// The game's tick, before `render`: a `feedback` canvas is drawn once
    /// for each (crates/gay-render/src/gpu/canvases.rs).
    #[wasm_bindgen(js_name = setTick)]
    pub fn set_tick(&mut self, tick: f64) {
        self.gpu.tick = tick as u64;
    }

    /// Take the game's particle systems (JSON of `particle-registry`).
    #[wasm_bindgen(js_name = setParticles)]
    pub fn set_particles(&mut self, json: &str) {
        let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        self.gpu.set_particles(&v);
    }

    /// The share of cosmetic particles drawn, 0..1 (`vfx-quality`).
    #[wasm_bindgen(js_name = setVfxQuality)]
    pub fn set_vfx_quality(&mut self, q: f64) {
        self.gpu.vfx_quality = q.clamp(0.0, 1.0);
    }

    /// Work `{particles ...}` out on the GPU where the shader can take the
    /// system (crates/gay-render/src/particles_gpu.rs), else on the CPU.
    #[wasm_bindgen(js_name = setGpuParticles)]
    pub fn set_gpu_particles(&mut self, on: bool) {
        self.gpu.gpu_particles = on;
    }

    /// Files the renderer needs from `assets/` and has not been given yet.
    #[wasm_bindgen(js_name = takeWanted)]
    pub fn take_wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.files.0.borrow_mut().wanted).into_iter().collect()
    }

    #[wasm_bindgen(js_name = addFile)]
    pub fn add_file(&mut self, file: &str, bytes: Vec<u8>) {
        self.files.0.borrow_mut().have.insert(file.to_string(), Some(bytes));
        // A canvas drawn while it was on its way (a font, an image) left it
        // out, and one whose commands don't change isn't drawn again.
        self.gpu.redraw_canvases();
    }

    #[wasm_bindgen(js_name = addMissing)]
    pub fn add_missing(&mut self, file: &str) {
        self.files.0.borrow_mut().have.insert(file.to_string(), None);
    }

    /// A `mesh-make` or `mesh-free` effect (crates/gay-render/src/gpu/ `mesh_effect`), as JSON.
    #[wasm_bindgen(js_name = meshEffect)]
    pub fn mesh_effect(&mut self, effect_json: &str) {
        match crate::load::load::<crate::load::Json>(effect_json.as_bytes()) {
            Ok(crate::load::Json(e)) => self.gpu.mesh_effect(&e),
            Err(e) => web_sys::console::error_1(&format!("mesh effect: {e}").into()),
        }
    }

    /// The bytes of an `"as" "image"` http response (web/http.js): decoded
    /// (crates/gay-http `image_response`) and drawn by `name` from now on when
    /// the status is 2xx. Returns the request's answer as JSON.
    #[wasm_bindgen(js_name = addImage)]
    pub fn add_image(&mut self, status: u16, name: &str, bytes: Vec<u8>) -> String {
        let a = crate::engine_http::image_response(status, name, &bytes);
        if let Some((n, img)) = a.image {
            self.gpu.add_image(&n, img.0);
        }
        a.value.to_string()
    }

    /// Copy the frame `video` shows now into the picture `name` (a video's
    /// id, #908, web/video.js), drawn by that name like an image. False when
    /// it has no frame yet or is larger than this GPU allows.
    #[wasm_bindgen(js_name = videoFrame)]
    pub fn video_frame(&mut self, name: &str, video: web_sys::HtmlVideoElement) -> bool {
        let (w, h) = (video.video_width(), video.video_height());
        let Some(texture) = self.gpu.live_texture(name, w, h) else { return false };
        self.gpu.queue.copy_external_image_to_texture(
            &wgpu::CopyExternalImageSourceInfo { source: wgpu::ExternalImageSource::HTMLVideoElement(video), origin: wgpu::Origin2d::ZERO, flip_y: false },
            wgpu::CopyExternalImageDestInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
                color_space: wgpu::PredefinedColorSpace::Srgb,
                premultiplied_alpha: false,
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        true
    }

    /// Has the picture `name` a video frame now? (A reload of the assets forgets them.)
    #[wasm_bindgen(js_name = hasLiveImage)]
    pub fn has_live_image(&self, name: &str) -> bool {
        self.gpu.has_live(name)
    }

    /// An `image-drop` effect's name: forget that http image.
    #[wasm_bindgen(js_name = dropImage)]
    pub fn drop_image(&mut self, name: &str) {
        self.gpu.drop_image(name);
    }

    /// Draw the CJK characters a font lacks with `f` (the `font-fallback`
    /// effect, web/fallback-font.js), or as the font's missing glyph (null).
    /// `f(char, emPx)` returns null or `{w, h, x, y, data}`: a w x h RGBA
    /// bitmap (white, coverage in alpha) whose top left is (x, y) from the
    /// pen on the baseline, placed in the character's cell.
    #[wasm_bindgen(js_name = setFontFallback)]
    pub fn set_font_fallback(&mut self, f: Option<js_sys::Function>) {
        let fallback = f.map(|f| -> gpu::FontFallback {
            Box::new(move |c, em_px| {
                let r = f.call2(&JsValue::NULL, &JsValue::from_str(&c.to_string()), &JsValue::from_f64(em_px as f64)).ok()?;
                let num = |k: &str| js_sys::Reflect::get(&r, &JsValue::from_str(k)).ok().and_then(|v| v.as_f64());
                let (w, h) = (num("w")? as u32, num("h")? as u32);
                let data = js_sys::Reflect::get(&r, &JsValue::from_str("data")).ok()?;
                let rgba = js_sys::Uint8Array::new(&data).to_vec();
                if w == 0 || h == 0 || rgba.len() != (w * h * 4) as usize {
                    return None;
                }
                Some(fonts::Raster { w, h, offset: [num("x")? as f32, num("y")? as f32], rgba })
            })
        });
        self.gpu.set_font_fallback(fallback);
    }

    /// Forget every asset and made mesh (another game).
    #[wasm_bindgen(js_name = clearAssets)]
    pub fn clear_assets(&mut self) {
        *self.files.0.borrow_mut() = Files::default();
        self.gpu.clear_assets();
    }

    /// Forget every asset file loaded (one changed); meshes the game made stay.
    #[wasm_bindgen(js_name = reloadAssets)]
    pub fn reload_assets(&mut self) {
        *self.files.0.borrow_mut() = Files::default();
        self.gpu.reload_assets();
    }

    /// How the logical canvas fills the drawing buffer: the game's `scale`
    /// config ("fit", "integer" or "stretch"; anything else is "fit").
    #[wasm_bindgen(js_name = setScaling)]
    pub fn set_scaling(&mut self, mode: &str) {
        self.gpu.scaling = gpu::Scaling::parse(mode).unwrap_or_default();
    }

    /// The game's `filter` config: "linear" draws sprites and tilemaps
    /// smoothly (bilinear with mipmaps) unless a command says otherwise;
    /// anything else is "nearest".
    #[wasm_bindgen(js_name = setFilter)]
    pub fn set_filter(&mut self, mode: &str) {
        self.gpu.linear = mode == "linear";
    }

    /// The game's `transparent` config: the canvas shows the page behind
    /// it where the frame is clear. Returns why not when this canvas can
    /// only be opaque.
    #[wasm_bindgen(js_name = setTransparent)]
    pub fn set_transparent(&mut self, on: bool) -> Option<String> {
        // Off: the canvas's own default (the first mode it offers, as
        // get_default_config chose), which may not be Opaque.
        let mode = if on { gpu::see_through_mode(&self.alpha_modes) } else { self.alpha_modes.first().copied() };
        let Some(mode) = mode else {
            return on.then(|| "transparent: this canvas can only be opaque".to_string());
        };
        self.gpu.transparent = on;
        if self.config.alpha_mode != mode {
            self.config.alpha_mode = mode;
            self.surface.configure(&self.gpu.device, &self.config);
        }
        None
    }

    /// The game's `hdr` config: draw in 16-bit float colour. Returns why
    /// not when this GPU can't (the game then draws in 8 bits).
    #[wasm_bindgen(js_name = setHdr)]
    pub fn set_hdr(&mut self, on: bool) -> Option<String> {
        self.gpu.set_hdr(on)
    }

    /// The game's font fallback lists, as JSON `{font: [fallback ...]}`
    /// (config `fonts` entries like `{name: mono, fallback: [huninn]}`): a
    /// character a font lacks comes from the first of them that has it,
    /// as on the desktop (crates/gay-render/src/gpu/ set_font_fallbacks).
    #[wasm_bindgen(js_name = setFontFallbacks)]
    pub fn set_font_fallbacks(&mut self, json: &str) {
        let f: fonts::Fallbacks = serde_json::from_str(json).unwrap_or_default();
        self.gpu.set_font_fallbacks(&f);
    }

    /// Draw the F1 overlay over the next frames, until `hideOverlay`: the
    /// numbers in `meter` at `now` (milliseconds), beside the view that is
    /// shown (`packed_view`, or the JSON list `view`) at `tick`. `ui` is the size
    /// of a font pixel in device pixels, `extra` more lines under the stats,
    /// and the sizes are `render`'s.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = showOverlay)]
    pub fn show_overlay(
        &mut self,
        meter: &mut FrameHistory,
        packed_view: Option<Vec<u8>>,
        view: Option<String>,
        width: u32,
        height: u32,
        target_width: u32,
        target_height: u32,
        tick: f64,
        now: f64,
        ui: f32,
        paused: bool,
        extra: Vec<String>,
    ) {
        let commands = match packed_view {
            Some(p) => node::count_commands(packed::commands(&p)),
            None => {
                let list: Vec<Value> = view.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
                node::count_commands(&list)
            }
        };
        let size = (width.max(1), height.max(1));
        let scale = gpu::viewport((target_width.max(1), target_height.max(1)), size, self.gpu.scaling)[2] / size.0 as f32;
        let shown = Shown {
            tick: tick.max(0.0) as u64,
            commands,
            history: None,
            extra,
            paused,
            cursor: None,
            size: (size.0 as f32, size.1 as f32),
            px: ui.max(1.0) / scale.max(0.01),
        };
        self.gpu.hud = meter.overlay(now, self.gpu.gpu_timing(), &shown);
    }

    #[wasm_bindgen(js_name = hideOverlay)]
    pub fn hide_overlay(&mut self) {
        self.gpu.hud.clear();
    }

    /// Answer `pick` effects (a JSON list of `{"pick" [x y] "tag" t}`)
    /// against a view (JSON) at the logical size `width` x `height`: which
    /// draw ids are under each point, as JSON `{t: [id ...]}`, topmost first.
    /// The same code as the desktop's (crates/gay-render/src/draw/); nothing is drawn.
    pub fn pick(&mut self, view: &str, width: u32, height: u32, picks: &str) -> String {
        let view: Vec<Value> = match serde_json::from_str(view) {
            Ok(Value::Array(a)) => a,
            Ok(Value::Null) | Err(_) => Vec::new(),
            Ok(v) => vec![v],
        };
        let picks: Vec<Value> = match serde_json::from_str(picks) {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        self.gpu.pick(&view, (width.max(1), height.max(1)), &picks).to_string()
    }

    /// `pick` for a packed view (crates/gay-render/src/packed.rs), as the runtime (runtime.rs) hands it over.
    #[wasm_bindgen(js_name = pickPacked)]
    pub fn pick_packed(&mut self, view: &[u8], width: u32, height: u32, picks: &str) -> String {
        let picks: Vec<Value> = match serde_json::from_str(picks) {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        self.gpu.pick(packed::commands(view), (width.max(1), height.max(1)), &picks).to_string()
    }

    /// Show hosted game `id` in `viewport` commands (src/host.rs): `json`
    /// is `{"view" [...], "size" [w h], "scale" s, "background" c, "error"
    /// e "before" b}`, or null to forget the game. `before` is the view of the
    /// update before (`true`: the view given last; missing: none), for a
    /// viewport's `between`. Its assets are asked for by
    /// `takeWanted` with their names scoped (`\u{1}id\u{1}file`).
    #[wasm_bindgen(js_name = setHosted)]
    pub fn set_hosted(&mut self, id: &str, json: &str) {
        let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        if v.is_null() {
            self.gpu.hosted.remove(id);
            return;
        }
        let num = |i: usize| v["size"].get(i).and_then(Value::as_u64).unwrap_or(1) as u32;
        let game = draw::HostedView {
            before: match v.get("before") {
                Some(Value::Bool(true)) => self.gpu.hosted.get(id).map(|g| g.view.clone()),
                Some(Value::Array(a)) => Some(std::sync::Arc::new(a.clone())),
                _ => None,
            },
            view: std::sync::Arc::new(v.get("view").and_then(Value::as_array).cloned().unwrap_or_default()),
            size: (num(0), num(1)),
            scale: v.get("scale").and_then(Value::as_str).unwrap_or("fit").to_string(),
            background: v.get("background").cloned().unwrap_or(Value::Null),
            error: v.get("error").and_then(Value::as_str).map(str::to_string),
            linear: v.get("filter").and_then(Value::as_str) == Some("linear"),
        };
        self.gpu.hosted.insert(id.to_string(), std::sync::Arc::new(game));
    }

    /// Answer a hosted game's own `pick` effects (JSON list) against its
    /// view, as JSON `{tag: [id ...]}`.
    #[wasm_bindgen(js_name = pickHosted)]
    pub fn pick_hosted(&mut self, id: &str, picks: &str) -> String {
        let picks: Vec<Value> = match serde_json::from_str(picks) {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        self.gpu.pick_hosted(id, &picks).to_string()
    }

    /// Draw into an offscreen texture instead of the canvas, so nothing is
    /// shown. For tests: the Chromium in cloud containers loses the WebGPU
    /// device on the first frame it shows, but draws offscreen fine
    /// (`?offscreen` in the page URL; web/render.e2e.mjs).
    #[wasm_bindgen(js_name = setOffscreen)]
    pub fn set_offscreen(&mut self, on: bool) {
        self.offscreen = on.then(|| self.offscreen_texture((self.config.width, self.config.height)));
    }

    /// Copy the next frame out of the GPU as well as showing it, for
    /// `takePixels()`. Tests use it: a page can't read a WebGPU canvas back
    /// reliably (and the container's Chromium can't show one), but the GPU
    /// can copy a frame out on every backend.
    pub fn capture(&mut self) {
        self.capture = true;
    }

    /// The frame `capture()` asked for, as `{width, height, data}` (RGBA
    /// bytes, sRGB, rows top to bottom), or undefined if no frame was
    /// captured since. Resolves once the GPU has finished the copy.
    #[wasm_bindgen(js_name = takePixels)]
    pub fn take_pixels(&mut self) -> js_sys::Promise {
        let Some(c) = self.captured.take() else {
            return js_sys::Promise::resolve(&JsValue::UNDEFINED);
        };
        wasm_bindgen_futures::future_to_promise(async move {
            let err = |e: String| JsValue::from_str(&format!("takePixels: {e}"));
            mapped(&c).await.map_err(err)?;
            let (w, h) = c.0.size;
            let out = c.0.rgba().map_err(err)?;
            let o = js_sys::Object::new();
            js_sys::Reflect::set(&o, &"width".into(), &w.into())?;
            js_sys::Reflect::set(&o, &"height".into(), &h.into())?;
            js_sys::Reflect::set(&o, &"data".into(), &js_sys::Uint8Array::from(&out[..]))?;
            Ok(o.into())
        })
    }

    /// Canvas `name` (as last drawn) as PNG bytes, for an fs `write` or
    /// `save-as` of it (#688; web/fs.js). Rejects when no canvas of that
    /// name is drawn.
    #[wasm_bindgen(js_name = canvasPng)]
    pub fn canvas_png(&mut self, name: &str) -> js_sys::Promise {
        self.read_canvas(name, false)
    }

    /// The whole picture of a view, drawn at the game's own size, as PNG
    /// bytes, for an fs `write` of the screen (web/fs.js): `packed_view`, or
    /// without it the JSON list `view`.
    #[wasm_bindgen(js_name = screenPng)]
    pub fn screen_png(&mut self, packed_view: Option<Vec<u8>>, view: Option<String>, width: u32, height: u32, background: &str, time: f32) -> js_sys::Promise {
        let hud = std::mem::take(&mut self.gpu.hud); // no F1 overlay, as on the desktop
        let copy = match packed_view {
            Some(p) => self.copy_frame(packed::commands(&p), width, height, width, height, background, time, None),
            None => {
                let list: Vec<Value> = view.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
                self.copy_frame(&list, width, height, width, height, background, time, None)
            }
        };
        self.gpu.hud = hud;
        wasm_bindgen_futures::future_to_promise(async move {
            mapped(&copy).await.map_err(|e| JsValue::from_str(&e))?;
            let png = copy.0.png().map_err(|e| JsValue::from_str(&e))?;
            Ok(js_sys::Uint8Array::from(&png[..]).into())
        })
    }

    /// A named canvas's pixels for a window of the page's own (web/desk.js):
    /// a promise of `{width, height, data}`, `data` straight-alpha RGBA
    /// (a Uint8ClampedArray, as `ImageData` takes it).
    #[wasm_bindgen(js_name = canvasPixels)]
    pub fn canvas_pixels(&mut self, name: &str) -> js_sys::Promise {
        self.read_canvas(name, true)
    }

    /// Copy a canvas back from the GPU: a PNG, or (`raw`) its pixels.
    fn read_canvas(&mut self, name: &str, raw: bool) -> js_sys::Promise {
        let copy = match self.gpu.canvas_copy(name) {
            Ok(c) => c,
            Err(e) => return js_sys::Promise::reject(&JsValue::from_str(&e)),
        };
        let copy = (copy, self.gpu.device.clone());
        wasm_bindgen_futures::future_to_promise(async move {
            mapped(&copy).await.map_err(|e| JsValue::from_str(&e))?;
            let copy = copy.0;
            if !raw {
                let png = copy.png().map_err(|e| JsValue::from_str(&e))?;
                return Ok(js_sys::Uint8Array::from(&png[..]).into());
            }
            let mut rgba = copy.rgba().map_err(|e| JsValue::from_str(&e))?;
            // Canvases hold premultiplied colour (the OVER blend onto a
            // clear target); ImageData wants it straight.
            gpu::unpremultiply_rgba(&mut rgba);
            let out = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&out, &"width".into(), &copy.size.0.into());
            let _ = js_sys::Reflect::set(&out, &"height".into(), &copy.size.1.into());
            let _ = js_sys::Reflect::set(&out, &"data".into(), &js_sys::Uint8ClampedArray::from(&rgba[..]).into());
            Ok(out.into())
        })
    }

    /// Draw a view (a JSON list of draw commands) at the logical size
    /// `width` x `height` into a `target_width` x `target_height` drawing
    /// buffer (the canvas in device pixels, so text, shapes and shaders are
    /// as sharp as on the desktop), with `background` (a JSON colour), shader
    /// time `time`, and an error message drawn on top when `overlay` is set.
    /// Returns messages for commands that could not be drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        view: &str,
        width: u32,
        height: u32,
        target_width: u32,
        target_height: u32,
        background: &str,
        time: f32,
        overlay: Option<String>,
    ) -> Result<Vec<String>, JsValue> {
        let view: Vec<Value> = match serde_json::from_str(view) {
            Ok(Value::Array(a)) => a,
            Ok(Value::Null) => Vec::new(),
            Ok(v) => vec![v],
            Err(e) => return Err(JsValue::from_str(&format!("view: {e}"))),
        };
        if self.capture {
            self.capture = false;
            self.captured = Some(self.copy_frame(&view, width, height, target_width, target_height, background, time, overlay.clone()));
        }
        self.draw(&view, width, height, target_width, target_height, background, time, overlay)
    }

    /// Draw only the canvases of a view no frame shows (`Gpu::advance_canvases`):
    /// `packed_view`, or without it the JSON list `view`.
    #[wasm_bindgen(js_name = advanceCanvases)]
    pub fn advance_canvases(&mut self, packed_view: Option<Vec<u8>>, view: Option<String>, width: u32, height: u32, tick: f64, time: f32) {
        (self.gpu.tick, self.gpu.time) = (tick as u64, time);
        let size = (width.max(1), height.max(1));
        match packed_view {
            Some(p) => self.gpu.advance_canvases(size, packed::commands(&p)),
            None => {
                let list: Vec<Value> = view.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
                self.gpu.advance_canvases(size, &list);
            }
        }
    }

    /// Whether the last frame drew a `feedback` canvas, for another tick than `tick`.
    pub fn feeding(&self, tick: f64) -> bool {
        self.gpu.feeding() && self.gpu.tick != tick as u64
    }

    /// `render` for a packed view (crates/gay-render/src/packed.rs), as the runtime (runtime.rs) hands it over:
    /// the commands are read in place, with no JSON on the way.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = renderPacked)]
    pub fn render_packed(
        &mut self,
        view: &[u8],
        width: u32,
        height: u32,
        target_width: u32,
        target_height: u32,
        background: &str,
        time: f32,
        overlay: Option<String>,
    ) -> Result<Vec<String>, JsValue> {
        if self.capture {
            self.capture = false;
            self.captured = Some(self.copy_frame(packed::commands(view), width, height, target_width, target_height, background, time, overlay.clone()));
        }
        self.draw(packed::commands(view), width, height, target_width, target_height, background, time, overlay)
    }
}

/// How many times a readback polls the GPU, 10 ms apart, before giving up:
/// 20 s. Software WebGPU takes about 2.4 s a frame on heavy posts, so the
/// wait has to outlast a few. The loop ends as soon as the copy is done.
const READBACK_POLLS: u32 = 2000;

/// Wait `ms` milliseconds (setTimeout), letting the browser run.
async fn sleep_ms(ms: i32) {
    let p = js_sys::Promise::new(&mut |resolve, _| {
        let set_timeout = js_sys::Reflect::get(&js_sys::global(), &"setTimeout".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
        if let Some(f) = set_timeout {
            let _ = f.call2(&JsValue::NULL, &resolve, &ms.into());
        } else {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(p).await;
}

fn parse_background(json: &str) -> [f32; 4] {
    serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|v| draw::parse_color(&v))
        .unwrap_or([0.05, 0.05, 0.08, 1.0])
}

impl Renderer {
    /// Draw the view into an offscreen texture the size of the canvas and
    /// start copying it out, for `takePixels()` and `screenPng()`.
    #[allow(clippy::too_many_arguments)]
    fn copy_frame<'v, N: node::Node<'v>>(
        &mut self,
        view: impl IntoIterator<Item = N>,
        width: u32,
        height: u32,
        target_width: u32,
        target_height: u32,
        background_json: &str,
        time: f32,
        overlay: Option<String>,
    ) -> Copied {
        let size = (target_width.max(1), target_height.max(1));
        let device = &self.gpu.device;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.gpu.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target = tex.create_view(&Default::default());
        self.gpu.time = time;
        self.gpu.render(&target, size, (width.max(1), height.max(1)), parse_background(background_json), view, overlay.as_deref());
        let row = (size.0 * 4).div_ceil(256) * 256;
        let device = &self.gpu.device;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture"),
            size: (row * size.1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.gpu.queue.submit([enc.finish()]);
        let bgra = matches!(self.gpu.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        (gpu::CanvasCopy { buf, size, row, bgra, half: false }, device.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw<'v, N: node::Node<'v>>(
        &mut self,
        view: impl IntoIterator<Item = N>,
        width: u32,
        height: u32,
        target_width: u32,
        target_height: u32,
        background: &str,
        time: f32,
        overlay: Option<String>,
    ) -> Result<Vec<String>, JsValue> {
        let bg = parse_background(background);
        let (w, h) = (width.max(1), height.max(1));
        let (tw, th) = (target_width.max(1), target_height.max(1));
        if (self.config.width, self.config.height) != (tw, th) {
            self.config.width = tw;
            self.config.height = th;
            self.surface.configure(&self.gpu.device, &self.config);
        }
        if self.offscreen.is_some() {
            let tex = match self.offscreen.take() {
                Some(t) if (t.width(), t.height()) == (tw, th) => t,
                _ => self.offscreen_texture((tw, th)),
            };
            let target = tex.create_view(&Default::default());
            self.gpu.time = time;
            let problems = self.gpu.render(&target, (tw, th), (w, h), bg, view, overlay.as_deref());
            self.offscreen = Some(tex);
            return Ok(self.unfetched(problems));
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            other => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Err(JsValue::from_str(&format!("no frame to draw into: {other:?}")));
            }
        };
        let target = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.gpu.format),
            ..Default::default()
        });
        self.gpu.time = time;
        let problems = self.gpu.render(&target, (tw, th), (w, h), bg, view, overlay.as_deref());
        self.gpu.queue.present(frame);
        Ok(self.unfetched(problems))
    }

    /// Drop problems about files the page is still fetching: it draws
    /// again when they arrive.
    fn unfetched(&self, mut problems: Vec<String>) -> Vec<String> {
        let files = self.files.0.borrow();
        problems.retain(|p| {
            !files.wanted.iter().any(|f| {
                // A hosted game's file is asked for by its scoped name.
                let f = draw::unscope(f).map_or(f.as_str(), |x| x.1);
                p.contains(f) || p.contains(f.rsplit_once('.').map_or(f, |x| x.0))
            })
        });
        problems
    }

    /// A texture to draw into instead of the canvas, the canvas's size.
    fn offscreen_texture(&self, size: (u32, u32)) -> wgpu::Texture {
        self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.gpu.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    }
}
