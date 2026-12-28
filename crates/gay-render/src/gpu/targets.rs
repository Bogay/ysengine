//! What copy passes and offscreen frames are made of: a full-screen pipeline, a render target
//! and its `Tex`.

use super::{Alpha, Tex};

/// A full-screen pass `wgsl` that draws into `format`, and the layout of its
/// bind group: a texture and a sampler, neither filtering.
pub(super) fn copy_pipeline(device: &wgpu::Device, label: &str, wgsl: &str, format: wgpu::TextureFormat) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        ..Default::default()
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(wgsl.into()) });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    (pipe, layout)
}

/// A texture of `size` pixels to draw into and then read (and `extra`), with
/// its view.
pub(super) fn target_texture(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, extra: wgpu::TextureUsages) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | extra,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// The `Tex` of a `target_texture`, drawn with `bind`, or with `smooth` (and
/// its view) under `filter: linear`.
pub(super) fn target_tex(texture: wgpu::Texture, view: wgpu::TextureView, bind: wgpu::BindGroup, smooth: Option<(wgpu::BindGroup, wgpu::TextureView)>, alpha: Alpha) -> Tex {
    let (w, h) = (texture.width() as f32, texture.height() as f32);
    Tex { bind, w, h, texture: Some(texture), name: None, smooth: smooth.map(Some), view: Some(view), wrap: Default::default(), alpha }
}
