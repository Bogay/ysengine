//! The engine's wgpu renderer in the browser. It compiles src/draw.rs,
//! src/gpu.rs and src/fonts.rs unchanged and draws the same view commands,
//! shaders included, on WebGPU or (failing that) WebGL2.
//!
//! The page owns asset loading: the renderer asks for `assets/<file>` with
//! `take_wanted()`, the page fetches it and hands it over with `add_file()`
//! (or `add_missing()`), then draws again.

use crate::{draw, fonts, gpu, node, packed, yaml_out};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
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

/// The engine's YAML writer (src/yaml_out.rs) for `fs` write effects, so
/// the browser writes the same bytes as the desktop. Takes and gives text.
#[wasm_bindgen(js_name = yamlDump)]
pub fn yaml_dump(json: &str) -> Result<String, JsError> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(yaml_out::to_yaml(&v))
}

/// The same for JSON (src/yaml_out.rs's indented JSON).
#[wasm_bindgen(js_name = jsonDump)]
pub fn json_dump(json: &str) -> Result<String, JsError> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(yaml_out::to_json(&v))
}

/// A font file's metrics per 1px em (src/fonts.rs `metrics`), as JSON
/// text: what the page hands the prelude as `engine-fonts`, the same numbers
/// the desktop gives it.
#[wasm_bindgen(js_name = fontMetrics)]
pub fn font_metrics(bytes: Vec<u8>) -> Result<String, JsError> {
    let font = crate::load::load::<crate::load_media::Font>(bytes).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(fonts::metrics(&font.0).to_string())
}

/// A packed view's commands (src/packed.rs) as the JSON text of a list,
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
}

/// Create a renderer on `canvas`, preferring WebGPU and falling back to
/// WebGL2. Rejects when neither works (the page then says it can't draw).
#[wasm_bindgen(js_name = createRenderer)]
pub async fn create_renderer(canvas: web_sys::HtmlCanvasElement, allow_webgpu: bool) -> Result<Renderer, JsValue> {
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
    let r = Renderer {
        gpu,
        surface,
        config,
        files,
        backend: format!("{:?}", adapter.get_info().backend),
        adapter: adapter.get_info().name,
        // SwiftShader and other CPU rasterisers (no GPU, or a blocked one).
        software: adapter.get_info().device_type == wgpu::DeviceType::Cpu
            || adapter.get_info().name.to_lowercase().contains("swiftshader")
            || adapter.get_info().name.to_lowercase().contains("llvmpipe"),
    };
    r.surface.configure(&r.gpu.device, &r.config);
    Ok(r)
}

#[wasm_bindgen]
impl Renderer {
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

    /// Files the renderer needs from `assets/` and has not been given yet.
    #[wasm_bindgen(js_name = takeWanted)]
    pub fn take_wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.files.0.borrow_mut().wanted).into_iter().collect()
    }

    #[wasm_bindgen(js_name = addFile)]
    pub fn add_file(&mut self, file: &str, bytes: Vec<u8>) {
        self.files.0.borrow_mut().have.insert(file.to_string(), Some(bytes));
    }

    #[wasm_bindgen(js_name = addMissing)]
    pub fn add_missing(&mut self, file: &str) {
        self.files.0.borrow_mut().have.insert(file.to_string(), None);
    }

    /// Forget every asset (another game, or a reload).
    #[wasm_bindgen(js_name = clearAssets)]
    pub fn clear_assets(&mut self) {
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

    /// Answer `pick` effects (a JSON list of `{"pick" [x y] "tag" t}`)
    /// against a view (JSON) at the logical size `width` x `height`: which
    /// draw ids are under each point, as JSON `{t: [id ...]}`, topmost first.
    /// The same code as the desktop's (src/draw.rs); nothing is drawn.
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

    /// `pick` for a packed view (src/packed.rs), as the runtime (runtime.rs) hands it over.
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
    /// e}`, or null to forget the game. Its assets are asked for by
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
            view: v.get("view").and_then(Value::as_array).cloned().unwrap_or_default(),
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
        self.draw(&view, width, height, target_width, target_height, background, time, overlay)
    }

    /// `render` for a packed view (src/packed.rs), as the runtime (runtime.rs) hands it over:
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
        self.draw(packed::commands(view), width, height, target_width, target_height, background, time, overlay)
    }
}

impl Renderer {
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
        let bg = serde_json::from_str::<Value>(background)
            .ok()
            .and_then(|v| draw::parse_color(&v))
            .unwrap_or([0.05, 0.05, 0.08, 1.0]);
        let (w, h) = (width.max(1), height.max(1));
        let (tw, th) = (target_width.max(1), target_height.max(1));
        if (self.config.width, self.config.height) != (tw, th) {
            self.config.width = tw;
            self.config.height = th;
            self.surface.configure(&self.gpu.device, &self.config);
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
        let mut problems = self.gpu.render(&target, (tw, th), (w, h), bg, view, overlay.as_deref());
        self.gpu.queue.present(frame);
        // Not problems yet: the page is fetching those files and draws again.
        let files = self.files.0.borrow();
        problems.retain(|p| {
            !files.wanted.iter().any(|f| {
                // A hosted game's file is asked for by its scoped name.
                let f = draw::unscope(f).map_or(f.as_str(), |x| x.1);
                p.contains(f) || p.contains(f.rsplit_once('.').map_or(f, |x| x.0))
            })
        });
        Ok(problems)
    }
}
