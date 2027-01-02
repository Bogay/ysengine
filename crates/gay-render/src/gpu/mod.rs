//! wgpu renderer: one pipeline drawing textured, colored triangles.

use crate::draw::{self, Batch, Glyph, GlyphImage, Textures, Vertex};
use crate::fonts;
use crate::mesh::{linear_to_srgb, srgb_to_linear};
use crate::shaping::{self, GlyphKey};
use ab_glyph::FontArc;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Where the renderer reads `assets/<file>` from: the game folder natively,
/// files the page fetched in the browser (web/engine).
pub trait Assets {
    /// The bytes of `assets/<file>`, `Err` when it does not exist, or
    /// `Ok(None)` while it is still loading (nothing is cached then, so the
    /// renderer asks again on a later frame).
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String>;

    /// The same files for a thread that reads them ahead (preload.rs), or
    /// None when only this reader can.
    fn background(&self) -> Option<Box<dyn Assets + Send>> {
        None
    }
}

impl Assets for PathBuf {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let path = self.join(file);
        std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn background(&self) -> Option<Box<dyn Assets + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The game's assets plus the folders of the games it hosts: a name made
/// with `draw::scope_prefix(id)` reads from game `id`'s assets (see
/// `Gpu::mount`), or, for a game not mounted, goes to the game's own reader
/// as it is.
struct Mounts {
    own: Box<dyn Assets>,
    hosted: HashMap<String, Box<dyn Assets>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Mounts {
    /// A reader for a thread that has `name` (scoped or not), and the name
    /// it has there.
    fn background(&self, name: &str) -> Option<(Box<dyn Assets + Send>, String)> {
        match draw::unscope(name).and_then(|(id, bare)| Some((self.hosted.get(id)?, bare))) {
            Some((a, bare)) => Some((a.background()?, bare.to_string())),
            None => Some((self.own.background()?, name.to_string())),
        }
    }
}

impl Assets for Mounts {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        match draw::unscope(file) {
            Some((id, bare)) => match self.hosted.get_mut(id) {
                Some(a) => a.read(bare),
                // Not mounted: the game's own reader gets the scoped name
                // (the browser's page fetches it from the hosted game).
                None => self.own.read(file),
            },
            None => self.own.read(file),
        }
    }
}

#[path = "../shader_glsl.rs"]
mod glsl;

mod assets;
mod batches;
mod canvases;
mod frame;
mod gi;
mod layer_reads;
mod live;
mod passes;
mod pipes;
mod post_sun;
mod pipeline;
mod preload;
mod setup;
mod shaders;
mod targets;
mod textures;
mod three;
pub use self::{pipeline::*, shaders::*, textures::*};
use self::{pipes::{Code, Kind, Pipes}, three::mesh_image};

/// Shared by every pipeline: uniforms, texture, and the vertex stage.
const COMMON: &str = include_str!("shaders/common.wgsl");

// DEFAULT_FS's `p` is draw::MAX_PARAMS floats as vec4s.
const _: () = assert!(draw::MAX_PARAMS == 14 * 4);

const DEFAULT_FS: &str = include_str!("shaders/default-fs.wgsl");

/// The built-in `post: bloom` step's passes (`Gpu::bloom_pass`), each a
/// fragment stage for the 2D pipeline over a full-canvas quad. Params:
/// `p[0]` = threshold, strength, radius; `p[1].xy` = the source's texel size
/// in uv. Bright parts are cut out at half size, halved a few times
/// (dual filtering: a tent of 5 taps down, 8 up) and summed back up, then
/// added over the frame.
const BUILTIN_FS: [&str; 5] = [
    // Prefilter: the 2x2 source texels under the pixel, kept past a soft threshold.
    include_str!("shaders/bloom-prefilter.wgsl"),
    // Down: half the size, a 5-tap tent.
    include_str!("shaders/bloom-down.wgsl"),
    // Up: twice the size, an 8-tap tent as wide as radius says; added over the level below.
    include_str!("shaders/bloom-up.wgsl"),
    // Add: the summed glow times strength (p[0].y, already over the levels).
    include_str!("shaders/bloom-add.wgsl"),
    // The built-in `post: tonemap` (TONEMAP_SHADER): colour times exposure
    // (p[0].x) through the ACES curve (Narkowicz's fit), so colours past
    // white roll off instead of clipping. In a layer the colour is
    // premultiplied, and glow added where nothing was drawn has alpha 0,
    // so the colour is mapped as it is and alpha kept.
    include_str!("shaders/tonemap.wgsl"),
];

struct Tex {
    bind: wgpu::BindGroup,
    w: f32,
    h: f32,
    /// Kept only for render targets (post-processing frames).
    texture: Option<wgpu::Texture>,
    /// A sprite's name, so its smooth copy can be made when first drawn
    /// with `filter: linear`.
    name: Option<String>,
    /// The smooth copy (mipmapped, linear sampler), made on first use;
    /// None inside when the file could not be read again. With its view,
    /// for `wrap`.
    smooth: Option<Option<(wgpu::BindGroup, wgpu::TextureView)>>,
    /// The image's own view, for `wrap` and `image_bind`.
    view: Option<wgpu::TextureView>,
    /// Bind groups with a repeating sampler for meshes and billboards with
    /// `repeat`, made on first use: `wrap_index(linear, repeat)`.
    wrap: [Option<wgpu::BindGroup>; 6],
    /// What its alpha holds, for sorting 3D draws (`Gpu::see_through`).
    alpha: Alpha,
}

/// The alpha of an image: all opaque; only opaque and clear texels (the
/// clear ones are cut out, so a nearest-filtered draw is still opaque); or
/// texels in between, which blend.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Alpha {
    Opaque,
    Cutout,
    Soft,
}

impl Alpha {
    fn of(rgba: &[u8]) -> Alpha {
        let mut a = Alpha::Opaque;
        for px in rgba.chunks_exact(4) {
            match px[3] {
                255 => {}
                // The 3D shader discards alpha under 1% (2.55 of 255).
                0..=2 => a = Alpha::Cutout,
                _ => return Alpha::Soft,
            }
        }
        a
    }
}

/// Which of the six repeating samplers (and `Tex::wrap` slots): smooth or
/// not, times repeat x only, y only or both. None without repeat.
fn wrap_index(linear: bool, repeat: [bool; 2]) -> Option<usize> {
    let axes = repeat[0] as usize | (repeat[1] as usize) << 1;
    (axes > 0).then(|| linear as usize * 3 + axes - 1)
}

/// Rasterizes a CJK character that a font lacks, at an em size in pixels,
/// placed in its cell (`fonts::cell_advance`): an installed font on the
/// desktop, the browser's own fonts on the web (`set_font_fallback`).
pub type FontFallback = Box<dyn FnMut(char, f32) -> Option<fonts::Raster>>;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The format of the targets `render` draws into (the window's).
    pub format: wgpu::TextureFormat,
    /// The format every pipeline draws in, and so of every frame of its own
    /// (posts, layers, canvases, bloom): `format`, or HDR_FORMAT for a game
    /// with `hdr` (`set_hdr`).
    draw_format: wgpu::TextureFormat,
    /// Whether this device can draw and blend in HDR_FORMAT, and whether
    /// the game asked for it (`set_hdr`).
    pub hdr_ok: bool,
    hdr_wanted: bool,
    /// An `hdr` game's frame, drawn in HDR_FORMAT and then copied into the
    /// target clamped (`present`), with the pass that copies it.
    hdr_frame: Option<(Tex, wgpu::BindGroup)>,
    present_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The pass that stretches a canvas over another window (`show_canvas`).
    blit_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The pipelines of 2D draws and meshes, by shader id (pipes.rs).
    pipes: Pipes,
    /// By shader id, what its pipelines are made from: 0 is the built-in
    /// shader, the rest come from `defshader`.
    codes: Vec<Arc<Code>>,
    /// The same for the built-in passes (BLOOM_SHADER + k).
    pass_codes: Vec<Arc<Code>>,
    /// Hosted games whose view has been drawn whole (`hosted_has_pipes`).
    hosted_shown: std::collections::HashSet<String>,
    pipeline_layout: wgpu::PipelineLayout,
    /// For shaders that read images by name: group 3 holds the normal map
    /// (or depth) and IMAGE_SLOTS images (`IMAGES`), and the pipelines'
    /// layout with it; with `clear_view`, what a slot with no image reads.
    image_layout: wgpu::BindGroupLayout,
    /// The bind groups `image_bind` made, by the views in them, so a shader
    /// whose images stay the same keeps its own from frame to frame.
    image_binds: std::cell::RefCell<ImageBinds>,
    /// What the draws in `pending` read, one after another (`frame_bytes`),
    /// and how many bytes of it are taken.
    frame_buf: Option<wgpu::Buffer>,
    frame_used: u64,
    /// The frame's commands so far, not sent yet (`submit_pending`).
    pending: Vec<wgpu::CommandBuffer>,
    /// The last frame's vertex lists, emptied, for the next one to fill
    /// (`keep_verts`).
    spare_verts: Vec<Vec<Vertex>>,
    /// The last frame's lists, for the next one to find read (`draw/kept.rs`).
    kept_lists: draw::KeptLists,
    image_pipeline_layout: wgpu::PipelineLayout,
    clear_view: wgpu::TextureView,
    /// By shader id: the images a `defshader` reads (only those that read any).
    shader_images: HashMap<u32, Vec<String>>,
    /// The params of shaders with `each` ones (`param(float each)`), by id.
    each_shaders: HashMap<u32, Arc<[draw::ShaderParam]>>,
    params_layout: wgpu::BindGroupLayout,
    pub shader_names: HashMap<String, (u32, Arc<[draw::ShaderParam]>)>,
    /// By shader id: why it can't draw 2D, and why it can't draw meshes
    /// (None: it can; see `ShaderSource`).
    shaders3d: HashMap<u32, (Option<String>, Option<String>)>,
    /// Shader ids with a vertex part (`ShaderSource::warps`): their draws
    /// are never culled.
    warping: std::collections::HashSet<u32>,
    /// Shader ids whose vertex part reads `smooth-normal`
    /// (`ShaderSource::reads_smooth`): a posed mesh they draw gets its
    /// outline normals.
    smoothing: std::collections::HashSet<u32>,
    /// Meshes posed for such a shader this frame, and the last: a character
    /// drawn plain and then with its outline is posed with outline normals
    /// from the first draw on, not twice.
    outlined: [std::collections::HashSet<u32>; 2],
    /// The game's shader table that `codes` was made from.
    shader_source: serde_json::Value,
    /// What `compile_shader` made of each shader in it, by name.
    shader_results: HashMap<String, Result<ShaderSource, String>>,
    /// The game's particle systems (and its hosted games', scoped), for
    /// `{particles ...}` commands.
    particles: gay_particles::Library,
    /// The share of cosmetic particles drawn, 0..1 (`vfx-quality`).
    pub vfx_quality: f64,
    /// Work `{particles ...}` out on the GPU (crates/gay-render/src/particles_gpu.rs) where
    /// the shader can take the system, instead of on the CPU.
    pub gpu_particles: bool,
    /// The particle pipelines, made the first time a frame draws GPU particles.
    particle_gpu: Option<ParticleGpu>,
    uniform_layout: wgpu::BindGroupLayout,
    /// Seconds of game time, passed to shaders as `time`.
    pub time: f32,
    uniform: wgpu::Buffer,
    /// The frame's `light2d` lights (draw::MAX_LIGHTS slots), group 0 binding 1.
    lights: wgpu::Buffer,
    /// The lights' shadow map (SHADOW_FS), group 0 binding 2: SHADOW_W
    /// angles by draw::MAX_LIGHTS lights.
    shadow_map: wgpu::Texture,
    /// The shadow map's pass, made the first time a frame has occluders.
    shadow_gpu: Option<ShadowGpu>,
    uniform_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: Vec<Tex>,
    by_name: HashMap<String, Option<u32>>,
    /// Parsed `assets/<sheet>.atlas.json` files, or why one could not be read.
    atlases: HashMap<String, Result<HashMap<String, draw::Region>, String>>,
    assets: Mounts,
    fonts: HashMap<String, Option<FontArc>>,
    /// The same fonts for shaping (`None`: HarfRust can't read it, so its
    /// text is drawn and measured a character at a time).
    shapers: HashMap<String, Option<Arc<shaping::Face>>>,
    /// Each font's stack (it and its fallbacks) once all of them have loaded.
    stacks: HashMap<String, Arc<FontStack>>,
    glyphs: GlyphAtlas,
    /// Draws the CJK characters a font lacks (`set_font_fallback`).
    fallback: Option<FontFallback>,
    /// Each font's fallback fonts, from the game's config (`fonts` entries
    /// like `{name: mono, fallback: [huninn]}`; `set_font_fallbacks`).
    font_fallbacks: fonts::Fallbacks,
    /// What the last `font-fallback` effect asked for (crates/gay-desktop/src/sysfont.rs), so
    /// the same one again doesn't look for the font again.
    pub font_fallback_key: String,
    /// Engine draw commands drawn over the game's view (the F1/F2 dev tools).
    pub hud: Vec<serde_json::Value>,
    /// The hosted games that `viewport` commands show (see crates/gay/src/host.rs).
    pub hosted: draw::Hosted,
    /// How the logical canvas is placed in the render target.
    pub scaling: Scaling,
    /// The game's `config: filter` is `linear`: sprites and tilemaps without
    /// a `filter:` of their own draw smoothly.
    pub linear: bool,
    /// Bilinear and trilinear (between mip levels), for `filter: linear`.
    linear_sampler: wgpu::Sampler,
    /// The samplers that repeat, for a 3D draw's `repeat` (`wrap_index`).
    wrap_samplers: Vec<wgpu::Sampler>,
    /// Offscreen frames for `post` passes (ping-pong), with their size.
    post_targets: Vec<Tex>,
    post_size: (u32, u32),
    /// Bloom's frames, made for a post size: down k then up k for each
    /// level (half, quarter, ... the size), with their sizes.
    bloom_targets: Vec<Tex>,
    bloom_sizes: Vec<(u32, u32)>,
    /// Frames for layers (`draw::Layer`) and the post passes inside them
    /// and inside canvases, taken in turn through a frame (`layer_next`,
    /// back to 0 at each `render`); one is made again when it is wanted at
    /// another size, and those a frame didn't take are let go after it.
    layer_pool: Vec<Tex>,
    layer_next: usize,
    /// `U`'s camera part for post passes (`post_cam`); set while a frame's
    /// or layer's posts run, the default camera otherwise.
    post_cam: [f32; POST_CAM_FLOATS],
    /// While a frame or layer whose posts read depth is drawn: which of its
    /// 3D scenes (by index) `copy_depth` keeps.
    keep_depth: Option<usize>,
    /// While a frame or layer whose posts read the sun or the fog is drawn:
    /// which of its 3D scenes they see (`keep_post_sun`).
    sun_scene: Option<usize>,
    /// `U`'s sun part (`post_sun::floats`); zeros but while posts that read it run.
    post_sun: [f32; POST_SUN_FLOATS],
    /// What group 0 binds when no post reads the sun's shadow map: an empty
    /// one, and the sampler that compares with it.
    no_sun_map: wgpu::TextureView,
    /// Group 0 binds a scene's shadow map now (`keep_post_sun`).
    sun_bound: bool,
    sun_samp: wgpu::Sampler,
    /// The kept depth, packed into an RGBA8 frame (DEPTH_TEXTURE), and the
    /// pass that packs it (made the first time a post reads depth).
    depth_copy: Option<Tex>,
    depth_copy_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The `defshader` shaders that read depth (`depth` or `world-at`).
    pub depth_shaders: std::collections::HashSet<u32>,
    /// Shaders that read the scene's sun (`sun-dir`, `sunlit`, ...): an
    /// `unlit` mesh drawn with one still casts the sun's shadow, since its
    /// shader lights it.
    sun_shaders: std::collections::HashSet<u32>,
    /// Shaders that as a post read the sun, its shadow map or the fog of the
    /// 3D under them (`sun-dir`, `sunlit-at`, `fog-at`, ...).
    post_sun_shaders: std::collections::HashSet<u32>,
    /// The 3D pipeline, made the first time a view draws a mesh.
    three: Option<Three>,
    /// Uploaded meshes, and the id (or why not) for each name asked for.
    meshes: Vec<GpuMesh>,
    mesh_names: HashMap<String, Result<u32, String>>,
    /// Slots of meshes and sprites whose file was rewritten (`invalidate_assets`):
    /// the next load of the same name takes the slot over instead of growing.
    stale_meshes: HashMap<String, u32>,
    /// Names of meshes a game made (`mesh-make`): a file change keeps them.
    made_meshes: std::collections::HashSet<String>,
    /// The rig of each animated mesh (crates/gay-render/src/rig.rs), by mesh id.
    rigs: HashMap<u32, Arc<crate::mesh::rig::Rig>>,
    /// The image a mesh file colours itself with (`mesh_texture`), by mesh
    /// id: its image name and whether it may repeat.
    mesh_textures: HashMap<u32, (String, bool)>,
    /// Meshes posed by `anim` draws (`posed_mesh`), kept a frame so a pose
    /// drawn again is not skinned again, and their slots reused.
    posed: Vec<Posed>,
    stale_sprites: HashMap<String, u32>,
    /// `preload` reads files on a thread (`load_in_background`), and the thread.
    #[cfg(not(target_arch = "wasm32"))]
    background: bool,
    /// Its driver builds pipelines on another thread without holding up
    /// this one: Vulkan's does. (wgpu's GL holds its context all the while;
    /// the others are untried.)
    #[cfg(not(target_arch = "wasm32"))]
    builds_behind: bool,
    #[cfg(not(target_arch = "wasm32"))]
    loader: preload::Loader,
    /// Physical pixels per logical pixel in the last frame drawn, so picking
    /// lays out TTF text at the size already cached.
    last_scale: f32,
    /// GPU time per frame from timestamp queries; None when the device has
    /// none (WebGL2, some drivers).
    timer: Option<GpuTimer>,
    /// The view's `canvas` images by (scoped) name. One not drawn in a
    /// frame is dropped at its end, and its slot in `textures` goes to
    /// `spare_slots`.
    canvases: HashMap<String, Canvas>,
    /// Slots in `textures` that a dropped canvas or http image left (a 1x1
    /// stand-in in each), for the next ones.
    spare_slots: Vec<u32>,
    /// Images the game fetched over http (`"as" "image"`), by name: drawn
    /// like `assets/<name>.png` (uploaded on first use), kept over a code
    /// reload since no file brings them back, until `drop_image`. With a
    /// version, so a canvas drawn from one is drawn again when it changes.
    net_images: HashMap<String, (Arc<image::RgbaImage>, u64)>,
    /// The version the next http image gets.
    image_version: u64,
    /// Live images (live.rs): textures pictures are copied into on the GPU.
    live: HashMap<String, live::Live>,
    /// Each live image's version, as `net_images` has one.
    live_versions: HashMap<String, u64>,
    /// The canvases being drawn now (outermost first), each with the
    /// canvases it has drawn from so far: one can't draw itself.
    drawing_canvases: Vec<Drawing>,
    /// While a canvas is drawn: its background, which `draw_batches` clears
    /// the target to (no letterbox, clear stays clear).
    canvas_clear: Option<[f32; 4]>,
    /// The frame shows what is behind the window where it is clear
    /// (`transparent` in the config): the letterbox is cleared to nothing
    /// instead of black, and the frame keeps premultiplied alpha.
    pub transparent: bool,
    /// A frame is being drawn (`render`).
    in_frame: bool,
    /// The game's tick: a `feedback` canvas is drawn once for each.
    pub tick: u64,
    /// How many times a canvas was drawn (not found fresh), all told.
    pub canvas_draws: u64,
}

/// A `canvas` image (`draw::Builder::canvas`): its slot in `Gpu::textures`,
/// its size, the hash of what it holds, whether this frame drew it, which
/// drawing it holds (`version`), and the canvases (name, version) it drew
/// from: it is drawn again when one of those changes, too.
struct Canvas {
    id: u32,
    size: (u32, u32),
    key: u64,
    seen: bool,
    version: u64,
    deps: Vec<(String, u64)>,
    /// The canvases drawn inside it (a `canvas` in its `draw`).
    inner: Vec<String>,
    feedback: Option<Feedback>,
}

/// A canvas being drawn, and what it has used so far (`Canvas::deps`, `Canvas::inner`).
struct Drawing {
    name: String,
    deps: Vec<(String, u64)>,
    inner: Vec<String>,
}

impl Canvas {
    /// Its slots in `Gpu::textures`.
    fn slots(&self) -> impl Iterator<Item = u32> + use<> {
        [Some(self.id), self.feedback.map(|f| f.prev)].into_iter().flatten()
    }
}

/// What a `feedback` canvas keeps between ticks: the slot of the picture it
/// had a tick before (what its own name reads while it is drawn), and the
/// tick and shader time it was last drawn at.
#[derive(Clone, Copy)]
struct Feedback {
    prev: u32,
    tick: u64,
    time: f32,
}

/// The most ticks a `feedback` canvas is drawn for in one frame when it
/// missed some (`Gpu::advance_canvases` draws most; rollback skips views);
/// ticks past these are left out.
const MAX_FEEDBACK_STEPS: u64 = 8;

/// Frame timing on the GPU with timestamp queries. Each render pass of a
/// frame writes a pair of timestamps (start, end); a frame's GPU time is the
/// sum of its passes, so time the GPU sat idle between submits isn't
/// counted. The pairs are resolved into a buffer at the end of the frame and
/// read back without waiting: a frame's numbers arrive a frame or two later.
struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Readback buffers in turn, so a frame never waits on the GPU.
    reads: Vec<Readback>,
    /// The readback the frame's commands copy into, until `read`.
    resolved: Option<usize>,
    /// Nanoseconds per timestamp tick.
    period: f64,
    /// Queries this frame has used so far.
    used: std::cell::Cell<u32>,
    /// The latest frame's GPU ms, and the sum and count since the last take.
    last: Option<f64>,
    total_ms: f64,
    frames: u64,
}

/// Bind groups of images by their views (the normal map, then the images). A
/// view that is replaced makes a new key, so nothing here goes stale; those
/// not used for `KEEP` frames go, and let their textures go with them.
#[derive(Default)]
struct ImageBinds {
    made: HashMap<[wgpu::TextureView; draw::IMAGE_SLOTS + 1], (wgpu::BindGroup, u32)>,
    frame: u32,
}

impl ImageBinds {
    const KEEP: u32 = 4;

    fn end_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        let now = self.frame;
        self.made.retain(|_, (_, used)| now.wrapping_sub(*used) <= Self::KEEP);
    }
}

struct Readback {
    buf: wgpu::Buffer,
    /// Queries copied into it.
    count: u32,
    /// FREE, PENDING (map asked for) or MAPPED, set by the map callback.
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
}

/// Timestamp pairs a frame can have: one per render pass (the 2D passes,
/// a pass per 3D scene, one per `post` shader). Passes past this go untimed.
const TIMER_PASSES: u32 = 64;
const TIMER_READS: usize = 3;
const FREE: u8 = 0;
const PENDING: u8 = 1;
const MAPPED: u8 = 2;

impl GpuTimer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuTimer> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let n = TIMER_PASSES * 2;
        let bytes = n as u64 * 8;
        let set = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("gpu timer"), ty: wgpu::QueryType::Timestamp, count: n });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu timer resolve"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let reads = (0..TIMER_READS)
            .map(|_| Readback {
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu timer read"),
                    size: bytes,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                count: 0,
                state: Default::default(),
            })
            .collect();
        Some(GpuTimer {
            set,
            resolve,
            reads,
            resolved: None,
            period: queue.get_timestamp_period() as f64,
            used: Default::default(),
            last: None,
            total_ms: 0.0,
            frames: 0,
        })
    }

    /// A new frame: take in the timings that came back since the last one.
    fn begin(&mut self, device: &wgpu::Device) {
        self.used.set(0);
        self.collect(device);
    }

    fn pass(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let i = self.used.get();
        if i + 2 > TIMER_PASSES * 2 {
            return None;
        }
        self.used.set(i + 2);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(i),
            end_of_pass_write_index: Some(i + 1),
        })
    }

    /// Read the frames whose timings are back. Never waits (on the web the
    /// browser runs the callbacks; natively a poll does).
    fn collect(&mut self, device: &wgpu::Device) {
        use std::sync::atomic::Ordering;
        let _ = device.poll(wgpu::PollType::Poll);
        for r in &mut self.reads {
            if r.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            let ticks = {
                let slice = r.buf.slice(..r.count as u64 * 8);
                match slice.get_mapped_range() {
                    Ok(data) => {
                        let stamps: &[u64] = bytemuck::cast_slice(&data);
                        Some(stamps.chunks_exact(2).map(|p| p[1].saturating_sub(p[0])).sum::<u64>())
                    }
                    Err(_) => None,
                }
            };
            r.buf.unmap();
            r.state.store(FREE, Ordering::Release);
            if let Some(ticks) = ticks {
                let ms = ticks as f64 * self.period / 1e6;
                self.last = Some(ms);
                self.total_ms += ms;
                self.frames += 1;
            }
        }
    }

    /// The commands that resolve the frame's timestamps, to submit after its
    /// passes and before `read`. When every readback is still in flight (the
    /// GPU is frames behind), there are none and this frame goes untimed.
    fn resolve(&mut self, device: &wgpu::Device) -> Option<wgpu::CommandBuffer> {
        use std::sync::atomic::Ordering;
        let used = self.used.get();
        if used == 0 {
            return None;
        }
        let at = self.reads.iter().position(|r| r.state.load(Ordering::Acquire) == FREE)?;
        let r = &mut self.reads[at];
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gpu timer") });
        enc.resolve_query_set(&self.set, 0..used, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &r.buf, 0, used as u64 * 8);
        r.count = used;
        self.resolved = Some(at);
        Some(enc.finish())
    }

    /// Ask for the timestamps of the frame just submitted back.
    fn read(&mut self) {
        use std::sync::atomic::Ordering;
        let Some(r) = self.resolved.take().map(|i| &self.reads[i]) else { return };
        r.state.store(PENDING, Ordering::Release);
        let state = r.state.clone();
        r.buf.slice(..r.count as u64 * 8).map_async(wgpu::MapMode::Read, move |res| {
            state.store(if res.is_ok() { MAPPED } else { FREE }, Ordering::Release);
        });
    }
}

/// Whether the adapter rasterises on the CPU (lavapipe, llvmpipe,
/// SwiftShader). Browsers don't always say so in the device type (WebGPU
/// reports only "fallback adapter"), so the name counts too.
pub fn software_adapter(info: &wgpu::AdapterInfo) -> bool {
    let name = info.name.to_lowercase();
    info.device_type == wgpu::DeviceType::Cpu || ["swiftshader", "llvmpipe", "lavapipe"].iter().any(|s| name.contains(s))
}

/// Whether `{particles ...}` is worked out on the GPU: yes on a real GPU. A
/// software adapter runs the vertex shader on the CPU, where the CPU
/// evaluator is faster. `GAY_PARTICLES=cpu|gpu` decides instead.
fn gpu_particles_default(adapter: &wgpu::Adapter) -> bool {
    match std::env::var("GAY_PARTICLES").as_deref() {
        Ok("cpu") => false,
        Ok("gpu") => true,
        _ => !software_adapter(&adapter.get_info()),
    }
}

/// The shadow map's pass (SHADOW_FS): its pipeline, its bind group (the
/// lights and the edges) and the occluder edge texture it reads.
struct ShadowGpu {
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    edges: wgpu::Texture,
}

/// What drawing GPU particles needs (crates/gay-render/src/particles_gpu.rs).
struct ParticleGpu {
    /// Its pipelines are in `Pipes`, as PARTICLE_SHADER's.
    code: Arc<Code>,
    pipeline_layout: wgpu::PipelineLayout,
    layout: wgpu::BindGroupLayout,
    indices: wgpu::Buffer,
    /// The programs' uniform buffer, kept between frames and grown when a
    /// frame needs more slots, with its bind group and size in bytes.
    programs: Option<(wgpu::Buffer, wgpu::BindGroup, u64)>,
}

struct Three {
    /// The built-in shader's pipelines' layout; for `defshader` shaders on
    /// meshes the 3D groups plus the shader's params (group 2, as in 2D);
    /// and the same for shaders that read images by name: group 3 holds
    /// them (`Gpu::image_layout`, as in 2D).
    default_layout: wgpu::PipelineLayout,
    shader_layout: wgpu::PipelineLayout,
    image_shader_layout: wgpu::PipelineLayout,
    /// Each scene gets its own uniforms (camera and light), since a frame
    /// may draw several.
    layout: wgpu::BindGroupLayout,
    depth: Option<(wgpu::TextureView, (u32, u32))>,
    /// The sun's shadow maps (made when a scene first asks for one), a
    /// one-texel map bound when it doesn't, the sampler that compares
    /// against them, and the depth-only pipeline and its layout.
    shadow: Option<SunMaps>,
    /// Maps of its own for the scene whose sun the posts read, made when
    /// another scene drawn after it would draw over `shadow`.
    post_shadow: Option<SunMaps>,
    no_shadow: wgpu::TextureView,
    shadow_samp: wgpu::Sampler,
    shadow_pipe: wgpu::RenderPipeline,
    shadow_layout: wgpu::BindGroupLayout,
    gi: std::sync::Mutex<Option<gi::State>>,
    /// Draws a camera's `sky` behind everything, depth untouched.
    sky_pipe: wgpu::RenderPipeline,
}

/// The sun's shadow maps, one a cascade, side by side in one texture (`grid`
/// columns and rows of tiles of `size` texels), so the shaders bind one map
/// however many there are.
struct SunMaps {
    view: wgpu::TextureView,
    size: u32,
    grid: [u32; 2],
}

/// The shadow maps `draw_3d` drew for a scene: their texture, and `U3`'s members.
struct DrawnShadows {
    view: wgpu::TextureView,
    floats: [f32; U3_SHADOW],
}

/// The columns and rows of tiles that hold `n` cascades.
fn cascade_grid(n: usize) -> [u32; 2] {
    [if n > 1 { 2 } else { 1 }, if n > 2 { 2 } else { 1 }]
}

/// A mesh slot holding a rig's pose (`Gpu::posed_mesh`).
struct Posed {
    /// The animated mesh it poses (None: free) and the pose: per layer the
    /// clip, and the bits of its time and weight.
    base: Option<u32>,
    key: Vec<(usize, u32, u32)>,
    /// Its slot in `meshes`.
    id: u32,
    /// Drawn this frame: not to be posed again until the next.
    used: bool,
    /// Its vertices have their outline normals (`smooth-normal`); without,
    /// each has its own normal there.
    smooth: bool,
}

struct GpuMesh {
    /// None for a mesh without triangles.
    buffers: Option<(wgpu::Buffer, wgpu::Buffer)>,
    count: u32,
    /// Model-space (min, max), for picking and culling.
    bounds: ([f32; 3], [f32; 3]),
    /// A vertex colour has alpha under 1: it blends with what is behind.
    see_through: bool,
    /// Its index runs by material (`MeshData::parts`), for `parts:`.
    parts: Arc<[crate::mesh::MeshPart]>,
    cpu: Option<Arc<crate::mesh::MeshData>>,
}

impl GpuMesh {
    fn empty() -> GpuMesh {
        GpuMesh { buffers: None, count: 0, bounds: ([0.0; 3], [0.0; 3]), see_through: false, parts: Arc::from([]), cpu: None }
    }
}

/// Per-mesh-draw data, read as instance attributes: the model matrix, the
/// normal matrix (w of its first column: 1 unlit plus 2 for `fog: false`; of the second and third:
/// the uv offset, so no attribute is added for it: WebGL2 allows 16), and
/// the tint. Attributes in all: 14 (vertex 0-2, 11, 13; instance 3-10, 12), and
/// a shader's `each` params (`draw::MAX_EACH`) take the last two of WebGL2's 16.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    model: [f32; 16],
    normal: [[f32; 4]; 3],
    tint: [f32; 4],
    /// u offset, v offset, u scale, v scale: the part of the texture the uvs span.
    uv_rect: [f32; 4],
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

/// Floats in the 3D shader's uniforms (`U3`): a mat4, seven vec4s,
/// `MAX_POINT_LIGHTS` lights of three vec4s each, the size and time, then the
/// sun's shadow maps: a matrix and a vec4 for each of `MAX_CASCADES`, and two
/// vec4s, then the sky: the inverse view-projection and four vec4s, then two
/// vec4s for the depth shaders read (3776 bytes). The lights' tiles
/// (`lamps::Lit::tiles`, 1024 bytes of bits) come after them.
pub const U3_FLOATS: usize = 16 + 7 * 4 + crate::mesh::MAX_POINT_LIGHTS * crate::lamps::LIGHT_FLOATS + 4 + U3_SHADOW + U3_SKY + U3_DEPTH;
const U3_DEPTH: usize = 8;
const U3_SHADOW: usize = crate::mesh::MAX_CASCADES * (16 + 4) + 8;
const U3_SKY: usize = 16 + 16;

/// The sun's shadow map: depth only, drawn from the sun.
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The shadow pass: meshes into the sun's depth map, through its matrix.
const SHADOW_3D: &str = include_str!("shaders/shadow-3d.wgsl");

/// The 3D pass's uniforms, vertex shader and lighting, shared by the
/// built-in fragment shader (`DEFAULT_FS_3D`) and `defshader` ones on meshes
/// (`shader_module_source_3d`).
pub const COMMON_3D: &str = include_str!("shaders/common-3d.wgsl");

/// What a mesh shader that reads `depth`, `world-at` or `screen-pos` adds to
/// its module: the opaque meshes' depth, bound in group 0 (`Gpu::draw_3d`).
const DEPTH_3D: &str = include_str!("shaders/depth-3d.wgsl");

/// The 3D pass's vertex shader.
const VS_3D: &str = include_str!("shaders/vs-3d.wgsl");

/// The vertex shader of a `defshader` with a vertex part: as `VS_3D`, but
/// the world position goes through the game's `ys_vertex` first.
const VS_3D_WARP: &str = include_str!("shaders/vs-3d-warp.wgsl");

/// Lighting, cut-out and fog, shared by the 3D fragment shaders.
const FINISH_3D: &str = include_str!("shaders/finish-3d.wgsl");

/// `sunlit-at` and `fog-at`, for the 3D shaders that call them; `sun_at_2d`
/// is the same for posts.
const SUN_AT: &str = include_str!("shaders/sun-at.wgsl");

const DEFAULT_FS_3D: &str = include_str!("shaders/default-fs-3d.wgsl");

/// The camera's sky, drawn first in the 3D pass (after `COMMON_3D`).
const SKY_3D: &str = include_str!("shaders/sky-3d.wgsl");

/// Texture ids from here on name `post_targets`, not `textures`.
const POST_TEXTURE: u32 = 0xFFFF_0000;
/// Past POST_TEXTURE, ids from here on name `bloom_targets`.
const BLOOM_TEXTURE: u32 = 16;
/// Past POST_TEXTURE, ids from here on name `layer_pool` (and from
/// draw::LAYER_TEXTURE on, layers not yet drawn).
const LAYER_POOL: u32 = 0x1000;
/// Past POST_TEXTURE, this id names `depth_copy`.
const DEPTH_TEXTURE: u32 = 0x0F00;
const _: () = assert!(draw::LAYER_TEXTURE > POST_TEXTURE + LAYER_POOL && draw::LAYER_TEXTURE < BLOOM_SHADER);

/// Floats in COMMON's `U`: size, time, pad, then the post camera
/// (`post_cam`: two mat4s and two vec4s), then the sun and fog a post reads.
const U_FLOATS: usize = 4 + POST_CAM_FLOATS + POST_SUN_FLOATS;
const POST_CAM_FLOATS: usize = 16 + 16 + 4 + 4;
/// The sun's way and colour, the fog's colour and range, and the shadow maps
/// as `U3` has them.
const POST_SUN_FLOATS: usize = 4 * 4 + U3_SHADOW;

/// `U`'s camera part for a post pass over 3D drawn by `camera` through
/// `vp` (its view-projection on the canvas, `Scene3d::view_proj`).
fn post_cam(camera: &crate::mesh::Camera, vp: &crate::mesh::Mat4) -> [f32; POST_CAM_FLOATS] {
    let mut out = [0.0; POST_CAM_FLOATS];
    out[..16].copy_from_slice(vp);
    out[16..32].copy_from_slice(&invert4(vp).unwrap_or(crate::mesh::IDENTITY));
    out[32..35].copy_from_slice(&camera.pos);
    out[35] = 1.0;
    let d = [camera.target[0] - camera.pos[0], camera.target[1] - camera.pos[1], camera.target[2] - camera.pos[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
    out[36..39].copy_from_slice(&[d[0] / len, d[1] / len, d[2] / len]);
    out[39] = camera.far;
    out
}

/// `post_cam` of the default camera over a square canvas, for passes
/// with no 3D under them.
fn default_post_cam() -> [f32; POST_CAM_FLOATS] {
    let c = crate::mesh::Camera::default();
    post_cam(&c, &c.view_proj(1.0))
}

/// The inverse of a column-major 4x4 matrix, None when it has none.
fn invert4(m: &crate::mesh::Mat4) -> Option<crate::mesh::Mat4> {
    let a = |r: usize, c: usize| m[c * 4 + r] as f64;
    let mut inv = [0.0f64; 16];
    // Cofactors, transposed (the adjugate), in column-major order.
    for c in 0..4 {
        for r in 0..4 {
            let rows: Vec<usize> = (0..4).filter(|&k| k != c).collect();
            let cols: Vec<usize> = (0..4).filter(|&k| k != r).collect();
            let e = |i: usize, j: usize| a(rows[i], cols[j]);
            let det3 = e(0, 0) * (e(1, 1) * e(2, 2) - e(1, 2) * e(2, 1)) - e(0, 1) * (e(1, 0) * e(2, 2) - e(1, 2) * e(2, 0))
                + e(0, 2) * (e(1, 0) * e(2, 1) - e(1, 1) * e(2, 0));
            inv[c * 4 + r] = if (r + c) % 2 == 0 { det3 } else { -det3 };
        }
    }
    let det: f64 = (0..4).map(|k| a(0, k) * inv[k]).sum();
    if det.abs() < 1e-30 {
        return None;
    }
    Some(inv.map(|x| (x / det) as f32))
}

/// Texture 2 holds TTF glyphs, packed in shelves as they are first drawn:
/// the glyph atlas's first page. The other pages are textures made when the
/// ones before are full.
const GLYPH_TEXTURE: u32 = 2;
/// A page's side in pixels.
const GLYPH_ATLAS: u32 = 1024;
/// The pages kept from frame to frame (4 MB each). A frame may use more.
const GLYPH_PAGES: usize = 4;

/// A font and its fallback fonts that loaded: each as ab_glyph draws it and as HarfRust shapes it.
type FontStack = Vec<(FontArc, Arc<shaping::Face>)>;

#[derive(Default)]
struct GlyphAtlas {
    /// The pages: each one's slot in `Gpu::textures`, and the texture.
    pages: Vec<(u32, wgpu::Texture)>,
    /// The page being filled.
    page: usize,
    /// (font, em size in quarter pixels, char, outline in quarter pixels)
    /// -> advance per em and image.
    cache: HashMap<(String, u32, char, u32), (f32, Option<GlyphImage>)>,
    /// The same for shaped glyphs: (font, em size, glyph, outline) -> image.
    shaped: HashMap<(String, u32, GlyphKey, u32), Option<GlyphImage>>,
    /// Shelf packer: next free x, top of the current shelf, its height.
    x: u32,
    y: u32,
    row: u32,
}

impl GlyphAtlas {
    fn clear(&mut self) {
        self.cache.clear();
        self.shaped.clear();
        (self.page, self.x, self.y, self.row) = (0, 0, 0, 0);
    }

    /// Room for a w x h glyph (1px apart) on page `self.page`, which may be
    /// one that isn't made yet. Nothing placed before is given up: what this
    /// frame has drawn so far still reads it. `Gpu::trim_glyphs` starts over
    /// between frames.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w + 1 > GLYPH_ATLAS || h + 1 > GLYPH_ATLAS {
            return None;
        }
        if self.x + w + 1 > GLYPH_ATLAS {
            (self.x, self.y, self.row) = (0, self.y + self.row, 0);
        }
        if self.y + h + 1 > GLYPH_ATLAS {
            (self.page, self.x, self.y, self.row) = (self.page + 1, 0, 0, 0);
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h + 1);
        Some(at)
    }
}

pub use crate::draw::Scaling;

/// Where in the target the logical canvas is drawn: [x y w h] in target pixels.
pub fn viewport(target: (u32, u32), logical: (u32, u32), mode: Scaling) -> [f32; 4] {
    let (tw, th) = (target.0 as f32, target.1 as f32);
    let (lw, lh) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
    let fit = (tw / lw).min(th / lh);
    let s = match mode {
        Scaling::Stretch => return [0.0, 0.0, tw, th],
        Scaling::Integer if fit >= 1.0 => fit.floor(),
        _ => fit,
    };
    let (w, h) = (lw * s, lh * s);
    let (x, y) = ((tw - w) / 2.0, (th - h) / 2.0);
    if mode == Scaling::Integer {
        // Whole-pixel offsets keep every canvas pixel the same size on screen.
        return [x.floor(), y.floor(), w, h];
    }
    [x, y, w, h]
}

/// The logical canvas for a resizable game: the window divided by a whole
/// zoom in integer mode (the configured size is then the least it shows),
/// else by the display's scale factor.
pub fn resized_logical(window: (u32, u32), config: (u32, u32), mode: Scaling, scale_factor: f64) -> (u32, u32) {
    let k = match mode {
        Scaling::Integer => {
            let fit = (window.0 as f64 / config.0.max(1) as f64).min(window.1 as f64 / config.1.max(1) as f64);
            fit.floor().max(1.0)
        }
        _ => scale_factor.max(0.01),
    };
    (((window.0 as f64 / k).floor() as u32).max(1), ((window.1 as f64 / k).floor() as u32).max(1))
}

fn error_overlay(b: &mut draw::Builder, msg: &str, logical: (u32, u32)) {
    let (w, h) = (logical.0 as f32, logical.1 as f32);
    let size = if w >= 640.0 { 2.0 } else { 1.0 };
    let cols = ((w - 32.0) / (8.0 * size)) as usize;
    // Online play's problems (a player left, waiting for input) are not the
    // game's fault: they come as "[net] ..." and get their own heading.
    // A bad scene or prefab file comes as "[scene] ..." (crates/gay-core/src/scenes.rs).
    // "[crash] " and "[stopped] " are the crash screens (crates/gay-desktop/src/crash.rs).
    let (head, msg) = if let Some(m) = msg.strip_prefix("[net] ") {
        ("ONLINE GAME", m)
    } else if let Some(m) = msg.strip_prefix("[scene] ") {
        ("SCENE ERROR - fix the file and save", m)
    } else if let Some(m) = msg.strip_prefix("[crash] ") {
        // A panic the window survived (crates/gay-desktop/src/crash.rs).
        ("THE ENGINE CRASHED", m)
    } else if let Some(m) = msg.strip_prefix("[stopped] ") {
        // A bundled game's YS error, told to a player (crates/gay-desktop/src/crash.rs).
        ("THE GAME STOPPED", m)
    } else {
        ("YS ERROR - fix the code and save", msg)
    };
    let mut lines = vec![head.to_string(), String::new()];
    for l in msg.lines() {
        lines.extend(wrap(l, cols.max(10)));
    }
    let lh = 10.0 * size;
    let box_h = (lines.len() as f32 * lh + 24.0).min(h);
    let bg = serde_json::json!({"rect": [0, 0, w, box_h], "color": "#200a0ef0"});
    let _ = b.command(&bg);
    for (i, l) in lines.iter().enumerate() {
        let color = if i == 0 { [1.0, 0.45, 0.45, 1.0] } else { [1.0, 0.85, 0.85, 1.0] };
        b.text(l, 16.0, 12.0 + i as f32 * lh, size, color);
    }
}

/// Break a line into lines of at most `cols` characters, at spaces where it
/// can, keeping its indent. An empty line stays one empty line.
fn wrap(line: &str, cols: usize) -> Vec<String> {
    let rest = line.trim_start_matches(' ');
    let mut cur = " ".repeat((line.len() - rest.len()).min(cols / 2));
    let indent = cur.chars().count();
    let mut out = vec![];
    for word in rest.split(' ') {
        let n = cur.chars().count();
        if n > indent && n + 1 + word.chars().count() > cols {
            out.push(std::mem::take(&mut cur));
        } else if n > indent {
            cur.push(' ');
        }
        cur.push_str(word);
        // A word longer than a line is cut.
        while cur.chars().count() > cols {
            out.push(cur.chars().take(cols).collect());
            cur = cur.chars().skip(cols).collect();
        }
    }
    out.push(cur);
    out
}

pub fn instance() -> wgpu::Instance {
    instance_for(false)
}

/// The surface alpha mode for a transparent window: one that blends the
/// frame (premultiplied, as the renderer leaves it) over what is behind,
/// or None when the surface can only be opaque.
pub fn see_through_mode(modes: &[wgpu::CompositeAlphaMode]) -> Option<wgpu::CompositeAlphaMode> {
    use wgpu::CompositeAlphaMode as M;
    [M::PreMultiplied, M::Inherit].into_iter().find(|m| modes.contains(m))
}

/// Turn a see-through frame's premultiplied pixels into straight alpha,
/// as a PNG holds them.
pub fn unpremultiply(img: &mut image::RgbaImage) {
    unpremultiply_rgba(img.as_mut());
}

/// [`unpremultiply`] on RGBA bytes. The colour is sRGB-encoded, and it was
/// premultiplied in linear light (the blend runs there), so it is divided
/// there too: dividing the encoded bytes would brighten faint colours to
/// white.
pub fn unpremultiply_rgba(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let a = p[3];
        if a == 0 || a == 255 {
            continue;
        }
        let k = 255.0 / a as f32;
        for c in &mut p[..3] {
            let lin = (srgb_to_linear(*c as f32 / 255.0) * k).min(1.0);
            *c = (linear_to_srgb(lin) * 255.0).round() as u8;
        }
    }
}

/// The instance for a window that is see-through (`transparent`) or not.
/// On Windows a see-through window needs DX12 to present through
/// DirectComposition, which a window's plain swapchain can't do.
pub fn instance_for(transparent: bool) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    if transparent {
        desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    wgpu::Instance::new(desc)
}

impl Gpu {
    /// How many `defshader` shaders on meshes have their pipelines made
    /// (the engine's renderer tests check that they are warmed up front).
    pub fn mesh_shader_count(&self) -> usize {
        (1..self.codes.len() as u32).filter(|id| self.pipes.made.keys().any(|(i, k)| i == id && k.three)).count()
    }
}

/// The renderer's tests make one GPU device at a time: many devices made and
/// dropped at once on Mesa's software Vulkan (lavapipe) crashed the test
/// binary with SIGSEGV on CI runners once these tests had a binary of their
/// own (crates/gay-render, #890), where nothing else runs between them.
#[cfg(test)]
fn gpu_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_3d;
#[cfg(test)]
mod tests_pipes;
