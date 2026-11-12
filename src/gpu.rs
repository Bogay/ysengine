//! wgpu renderer: one pipeline drawing textured, colored triangles.

use crate::draw::{self, Batch, Textures, Vertex};
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use wgpu::util::DeviceExt;

const SHADER: &str = r#"
struct U { size: vec2<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32> };

@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VOut {
    var o: VOut;
    o.pos = vec4<f32>(pos.x / u.size.x * 2.0 - 1.0, 1.0 - pos.y / u.size.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    return o;
}

@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, i.uv) * i.color;
}
"#;

struct Tex {
    bind: wgpu::BindGroup,
    w: f32,
    h: f32,
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    uniform_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: Vec<Tex>,
    by_name: HashMap<String, Option<u32>>,
    assets: PathBuf,
}

/// Where in the target the logical canvas is drawn (letterboxed, aspect kept).
pub fn viewport(target: (u32, u32), logical: (u32, u32)) -> [f32; 4] {
    let s = (target.0 as f32 / logical.0 as f32).min(target.1 as f32 / logical.1 as f32);
    let (w, h) = (logical.0 as f32 * s, logical.1 as f32 * s);
    [(target.0 as f32 - w) / 2.0, (target.1 as f32 - h) / 2.0, w, h]
}

impl Gpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
        format: Option<wgpu::TextureFormat>,
        assets: PathBuf,
    ) -> Result<(Gpu, wgpu::Adapter)> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                force_fallback_adapter: false,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .context("no GPU adapter found")?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("ysengine"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await?;
        let format = match (format, surface) {
            (Some(f), _) => f,
            (None, Some(s)) => {
                let caps = s.get_capabilities(&adapter);
                caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0])
            }
            (None, None) => wgpu::TextureFormat::Rgba8UnormSrgb,
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2d"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("2d"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let mut gpu = Gpu {
            device,
            queue,
            format,
            pipeline,
            uniform,
            uniform_bind,
            tex_layout,
            sampler,
            textures: Vec::new(),
            by_name: HashMap::new(),
            assets,
        };
        gpu.add_texture(draw::ATLAS_W, draw::ATLAS_H, &draw::font_atlas());
        Ok((gpu, adapter))
    }

    fn add_texture(&mut self, w: u32, h: u32, rgba: &[u8]) -> u32 {
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            rgba,
        );
        let view = texture.create_view(&Default::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.textures.push(Tex { bind, w: w as f32, h: h as f32 });
        (self.textures.len() - 1) as u32
    }

    /// Forget loaded sprites so changed asset files are picked up.
    pub fn reload_assets(&mut self) {
        self.textures.truncate(1);
        self.by_name.clear();
    }

    /// Build geometry for a view and draw it into `target`.
    /// Returns messages for draw commands that could not be drawn.
    pub fn render(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        background: [f32; 4],
        view: &[serde_json::Value],
        overlay: Option<&str>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let batches = {
            let mut b = draw::Builder::new(self);
            for cmd in view {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            if let Some(msg) = overlay {
                error_overlay(&mut b, msg, logical);
            }
            b.batches
        };
        self.draw_batches(target, target_size, logical, background, &batches);
        problems
    }

    fn draw_batches(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        bg: [f32; 4],
        batches: &[Batch],
    ) {
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&[logical.0 as f32, logical.1 as f32, 0.0, 0.0]));
        let all: Vec<Vertex> = batches.iter().flat_map(|b| b.verts.iter().copied()).collect();
        let vbuf = (!all.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&all),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            // Clear the whole target to black (letterbox), then the canvas to bg.
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            let [vx, vy, vw, vh] = viewport(target_size, logical);
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.uniform_bind, &[]);
            // Background: a full-canvas quad (keeps the letterbox black).
            let (lw, lh) = (logical.0 as f32, logical.1 as f32);
            let bgq: Vec<Vertex> = [[0.0, 0.0], [lw, 0.0], [lw, lh], [0.0, 0.0], [lw, lh], [0.0, lh]]
                .map(|pos| Vertex { pos, uv: [4.0 / 128.0, 68.0 / 72.0], color: bg })
                .to_vec();
            let bgbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&bgq),
                usage: wgpu::BufferUsages::VERTEX,
            });
            pass.set_bind_group(1, &self.textures[0].bind, &[]);
            pass.set_vertex_buffer(0, bgbuf.slice(..));
            pass.draw(0..6, 0..1);
            if let Some(vbuf) = &vbuf {
                pass.set_vertex_buffer(0, vbuf.slice(..));
                let mut start = 0u32;
                for b in batches {
                    let n = b.verts.len() as u32;
                    pass.set_bind_group(1, &self.textures[b.texture as usize].bind, &[]);
                    pass.draw(start..start + n, 0..1);
                    start += n;
                }
            }
        }
        self.queue.submit([enc.finish()]);
    }

    /// Render offscreen and return RGBA8 pixels (for screenshots / tests).
    pub fn render_to_image(
        &mut self,
        size: (u32, u32),
        background: [f32; 4],
        view: &[serde_json::Value],
        overlay: Option<&str>,
    ) -> Result<image::RgbaImage> {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view_tex = tex.create_view(&Default::default());
        for p in self.render(&view_tex, size, size, background, view, overlay) {
            eprintln!("draw: {p}");
        }
        let row = (size.0 * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * size.1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| anyhow!("{e:?}"))?;
        let data = slice.get_mapped_range().map_err(|e| anyhow!("{e:?}"))?;
        let mut img = image::RgbaImage::new(size.0, size.1);
        let bgra = matches!(self.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let i = (y * row + x * 4) as usize;
                let p = &data[i..i + 4];
                let px = if bgra { [p[2], p[1], p[0], p[3]] } else { [p[0], p[1], p[2], p[3]] };
                img.put_pixel(x, y, image::Rgba(px));
            }
        }
        Ok(img)
    }
}

impl Textures for Gpu {
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        if let Some(id) = self.by_name.get(name) {
            return id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h));
        }
        let path = self.assets.join(format!("{name}.png"));
        let id = match image::open(&path) {
            Ok(img) => {
                let img = img.to_rgba8();
                Some(self.add_texture(img.width(), img.height(), &img))
            }
            Err(e) => {
                eprintln!("sprite {}: {e}", path.display());
                None
            }
        };
        self.by_name.insert(name.to_string(), id);
        id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h))
    }
}

fn error_overlay(b: &mut draw::Builder, msg: &str, logical: (u32, u32)) {
    let (w, h) = (logical.0 as f32, logical.1 as f32);
    let size = if w >= 640.0 { 2.0 } else { 1.0 };
    let cols = ((w - 32.0) / (8.0 * size)) as usize;
    let mut lines = vec!["YS ERROR - fix main.ys and save".to_string(), String::new()];
    for l in msg.lines() {
        let chars: Vec<char> = l.chars().collect();
        for chunk in chars.chunks(cols.max(10)) {
            lines.push(chunk.iter().collect());
        }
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

pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle())
}
