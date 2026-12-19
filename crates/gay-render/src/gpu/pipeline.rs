//! Pipelines, blending, canvas copies and the small helpers the passes share.

#[allow(unused_imports)]
use super::*;

/// A canvas on its way out of the GPU (`Gpu::canvas_copy`).
pub struct CanvasCopy {
    pub buf: wgpu::Buffer,
    pub size: (u32, u32),
    /// Bytes per row in `buf` (padded to wgpu's copy alignment).
    pub row: u32,
    /// The texture is BGRA: swap red and blue.
    pub bgra: bool,
    /// The texture is HDR_FORMAT (linear half floats), not 8-bit sRGB.
    pub half: bool,
}

impl CanvasCopy {
    /// The pixels as a PNG (RGBA, sRGB, as `shot` writes them), once `buf`
    /// is mapped.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let (w, h) = self.size;
        let rgba = self.rgba()?;
        let mut png = Vec::new();
        image::ImageEncoder::write_image(image::codecs::png::PngEncoder::new(&mut png), &rgba, w, h, image::ExtendedColorType::Rgba8).map_err(|e| format!("PNG: {e}"))?;
        Ok(png)
    }

    /// The pixels as RGBA bytes (sRGB, rows packed), once `buf` is mapped;
    /// unmaps it.
    pub fn rgba(&self) -> Result<Vec<u8>, String> {
        let (w, h) = self.size;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        {
            let data = self.buf.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
            for y in 0..h {
                let to = &mut rgba[(y * w * 4) as usize..][..(w * 4) as usize];
                if self.half {
                    let from = &data[(y * self.row) as usize..][..(w * 8) as usize];
                    for (o, c) in to.iter_mut().zip(from.chunks_exact(2)) {
                        *o = half_to_u8(u16::from_le_bytes([c[0], c[1]]));
                    }
                    // Alpha is stored as it is, not sRGB-encoded.
                    for (k, a) in from.chunks_exact(8).enumerate() {
                        to[k * 4 + 3] = (half_to_f32(u16::from_le_bytes([a[6], a[7]])).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                    continue;
                }
                to.copy_from_slice(&data[(y * self.row) as usize..][..(w * 4) as usize]);
                if self.bgra {
                    to.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                }
            }
        }
        self.buf.unmap();
        Ok(rgba)
    }
}

/// A half float (IEEE binary16) as an f32.
pub(super) fn half_to_f32(h: u16) -> f32 {
    let (sign, exp, frac) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as u32, (h & 0x3ff) as u32);
    let mag = match exp {
        0 => frac as f32 / 1024.0 / 16384.0,
        31 => if frac == 0 { f32::INFINITY } else { f32::NAN },
        _ => f32::from_bits(((exp + 112) << 23) | (frac << 13)),
    };
    if sign == 1 { -mag } else { mag }
}

/// A linear half-float colour channel as an 8-bit sRGB one, clamped.
pub(super) fn half_to_u8(h: u16) -> u8 {
    let c = half_to_f32(h);
    let c = if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) };
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

/// A batch's uniform slot: its shader's parameters, then its lit group's
/// ambient and which lights it gets (`YsParams` in the shaders).
pub(super) const PARAMS_SIZE: u64 = (draw::MAX_PARAMS * 4 + 32) as u64;

/// One `YsLight` is four vec4s.
pub(super) const LIGHT_SIZE: u64 = 64;
pub(super) const LIGHTS_SIZE: u64 = LIGHT_SIZE * draw::MAX_LIGHTS as u64;

/// Turns a batch's or scene's clip (x0 y0 x1 y1, logical pixels) into a
/// scissor box x y w h in the target's pixels, edges rounded so that clips
/// sharing an edge neither overlap nor leave a gap. None: nothing is left.
pub(super) fn clip_scissor(target: (u32, u32), logical: (u32, u32), [vx, vy, vw, vh]: [f32; 4]) -> impl Fn(Option<[f32; 4]>) -> Option<[u32; 4]> {
    let (kx, ky) = (vw / logical.0.max(1) as f32, vh / logical.1.max(1) as f32);
    move |clip| {
        let Some([x0, y0, x1, y1]) = clip else { return Some([0, 0, target.0, target.1]) };
        let px = |v: f32, k: f32, o: f32, max: u32| ((o + v * k).round().max(0.0) as u32).min(max);
        let (a, b) = (px(x0, kx, vx, target.0), px(y0, ky, vy, target.1));
        let (c, d) = (px(x1, kx, vx, target.0), px(y1, ky, vy, target.1));
        (c > a && d > b).then_some([a, b, c - a, d - b])
    }
}

/// How each `draw::Blend` mixes a fragment into the target. Colours are
/// straight (not premultiplied) alpha. `Add` adds the colour scaled by its
/// alpha.
pub fn blend_state(blend: draw::Blend) -> wgpu::BlendState {
    match blend {
        // Alpha builds up as "over" does (a + dst (1 - a)), so an opaque
        // target stays opaque and a clear `canvas` keeps the alpha drawn.
        draw::Blend::Alpha => wgpu::BlendState {
            color: wgpu::BlendState::ALPHA_BLENDING.color,
            alpha: wgpu::BlendComponent::OVER,
        },
        draw::Blend::Add => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        draw::Blend::Copy => wgpu::BlendState::REPLACE,
        // A layer's colours are already multiplied by its alpha (it was
        // drawn over clear with `Alpha`).
        draw::Blend::Over => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        draw::Blend::Plus => wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        },
    }
}

/// Packs the depth buffer into `Gpu::depth_copy`: one triangle over the
/// target, each pixel's depth (0..1) as 24 bits in r g b.
pub(super) const DEPTH_COPY: &str = include_str!("shaders/depth-copy.wgsl");

/// Copies an hdr frame into the target (`Gpu::present`): every pixel as
/// it is, clamped to 0..1 (the target's own sRGB encoding follows).
pub(super) const PRESENT: &str = include_str!("shaders/present.wgsl");

/// Stretches an image over the whole target (`Gpu::show_canvas`): one
/// triangle covering it, uv 0..1 across the target.
pub(super) const BLIT: &str = include_str!("shaders/blit.wgsl");

/// Two triangles over a whole `logical` canvas, uv 0..1 across it.
pub(super) fn full_quad(logical: (u32, u32)) -> Vec<Vertex> {
    let (w, h) = (logical.0 as f32, logical.1 as f32);
    [([0.0, 0.0], [0.0, 0.0]), ([w, 0.0], [1.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, 0.0], [0.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, h], [0.0, 1.0])]
        .map(|(pos, uv)| Vertex { pos, uv, color: [1.0; 4] })
        .to_vec()
}

/// Put the frames layers were drawn into (`ids`, by index in the builder's
/// `layers`) in place of their `draw::LAYER_TEXTURE` ids.
/// 3D draws can name them too (a mesh's `texture` drawn `into` by a group).
pub(super) fn place_layers(batches: &mut [Batch], scenes3d: &mut [draw::Scene3d], ids: &[u32]) {
    let place = |t: &mut u32| {
        if *t >= draw::LAYER_TEXTURE
            && let Some(&id) = ids.get((*t - draw::LAYER_TEXTURE) as usize)
        {
            *t = id;
            return true;
        }
        false
    };
    for b in batches.iter_mut() {
        // Images its shader reads by name (`image("glow" uv)`).
        for t in &mut b.images {
            place(t);
        }
        // A layer's colour is premultiplied: a sprite of it blends as such,
        // its tint premultiplied too (a half see-through sprite halves it all).
        if place(&mut b.texture) {
            b.blend = match b.blend {
                draw::Blend::Alpha => draw::Blend::Over,
                draw::Blend::Add => draw::Blend::Plus,
                other => other,
            };
            for v in &mut b.verts {
                let a = v.color[3];
                v.color = [v.color[0] * a, v.color[1] * a, v.color[2] * a, a];
            }
        }
    }
    for d in scenes3d.iter_mut().flat_map(|s| s.draws.iter_mut()) {
        place(&mut d.texture);
        if let Some(sh) = &mut d.shader {
            for t in &mut sh.2 {
                place(t);
            }
        }
    }
}

/// The same for the images post passes read by name.
pub(super) fn place_post_images(posts: &mut [draw::Post], ids: &[u32]) {
    for t in posts.iter_mut().flat_map(|p| p.2.iter_mut()) {
        if *t >= draw::LAYER_TEXTURE
            && let Some(&id) = ids.get((*t - draw::LAYER_TEXTURE) as usize)
        {
            *t = id;
        }
    }
}

/// A batch that draws texture `texture` over the whole canvas with
/// `shader` (a post pass or one of bloom's).
pub(super) fn quad_batch(texture: u32, shader: u32, params: [f32; draw::MAX_PARAMS], quad: &[Vertex], blend: draw::Blend) -> Batch {
    Batch { texture, shader, params, verts: quad.to_vec(), clip: None, linear: false, blend, particles: None, lit: None, normal: None, images: [0; draw::IMAGE_SLOTS] }
}

/// A shader's pipelines, one per blend mode, from one compiled module.
pub(super) fn make_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    src: &str,
) -> [wgpu::RenderPipeline; draw::Blend::ALL.len()] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("2d"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    draw::Blend::ALL.map(|blend| make_pipeline(device, layout, format, &module, blend_state(blend)))
}

pub(super) fn make_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    module: &wgpu::ShaderModule,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("2d"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
