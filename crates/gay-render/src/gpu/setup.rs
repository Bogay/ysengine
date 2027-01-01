//! Creating the renderer: the device, its pipelines, buffers and built-in textures (`Gpu::new`).

use super::*;

impl Gpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
        format: Option<wgpu::TextureFormat>,
        assets: impl Assets + 'static,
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
                label: Some("gay-engine"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                // GPU timing, where the adapter can (desktop and WebGPU, not WebGL2).
                required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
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

        Gpu::from_device(adapter, device, queue, format, assets)
    }

    /// The renderer on a device made elsewhere (`new` makes its own): for a host that shares its GPU
    /// device with the engine, such as another engine's Vulkan device wrapped with wgpu-hal, so the
    /// game draws straight into the host's textures instead of being read back and copied. `format` is
    /// the format of the views it draws into ([`Gpu::render`]'s `target`).
    pub fn from_device(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        assets: impl Assets + 'static,
    ) -> Result<(Gpu, wgpu::Adapter)> {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The frame's 2D lights.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(LIGHTS_SIZE),
                    },
                    count: None,
                },
                // Their shadow map.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The shadow map of the 3D a post covers (post_sun.rs).
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        // Vertex too: a mesh shader's vertex part reads its parameters.
        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(PARAMS_SIZE),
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
            // Group 3: a lit batch's normal map, bound like a texture.
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout), Some(&params_layout), Some(&tex_layout)],
            ..Default::default()
        });
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("images"),
            entries: &[0u32, 1, 2, 3, 4, 5, 6, 7].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                // A mesh shader's vertex part reads the named images too.
                visibility: if binding < 2 { wgpu::ShaderStages::FRAGMENT } else { wgpu::ShaderStages::VERTEX_FRAGMENT },
                ty: if binding == 1 || binding >= 6 {
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
                } else {
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    }
                },
                count: None,
            }),
        });
        let image_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("images"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout), Some(&params_layout), Some(&image_layout)],
            ..Default::default()
        });
        let clear_view = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("clear"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[0; 4],
            )
            .create_view(&Default::default());
        let default_wgsl = format!("{}{DEFAULT_FS}", common());
        let default_3d = format!("{COMMON_3D}{VS_3D}{FINISH_3D}{DEFAULT_FS_3D}");
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (U_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lights"),
            size: LIGHTS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d { width: SHADOW_W, height: draw::MAX_LIGHTS as u32, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let no_sun_map = three::shadow_texture(&device, [1, 1]);
        let sun_samp = three::shadow_sampler(&device);
        let uniform_bind = post_sun::uniform_bind(&device, &uniform_layout, &uniform, &lights, &shadow_map, &no_sun_map, &sun_samp);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let wrap_samplers = (0..6)
            .map(|i| {
                let filter = if i >= 3 { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
                let axes = i % 3 + 1;
                let mode = |bit: usize| if axes & bit != 0 { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("repeat"),
                    address_mode_u: mode(1),
                    address_mode_v: mode(2),
                    mag_filter: filter,
                    min_filter: filter,
                    mipmap_filter: if i >= 3 { wgpu::MipmapFilterMode::Linear } else { wgpu::MipmapFilterMode::Nearest },
                    ..Default::default()
                })
            })
            .collect();
        let hdr = adapter.get_texture_format_features(HDR_FORMAT);
        let hdr_ok = hdr.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
            && hdr.flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE | wgpu::TextureFormatFeatureFlags::FILTERABLE);
        let mut gpu = Gpu {
            device,
            queue,
            format,
            draw_format: format,
            hdr_ok,
            hdr_wanted: false,
            hdr_frame: None,
            present_pipe: None,
            blit_pipe: None,
            pipes: Pipes { now: true, ..Default::default() },
            codes: vec![Arc::new(Code::new(Some(default_wgsl), Some(default_3d), false, false))],
            pass_codes: BUILTIN_FS.iter().map(|fs| Arc::new(Code::new(Some(builtin_module_source(fs)), None, false, false))).collect(),
            hosted_shown: Default::default(),
            pipeline_layout: layout,
            image_layout,
            image_binds: Default::default(),
            frame_buf: None,
            frame_used: 0,
            pending: Vec::new(),
            spare_verts: Vec::new(),
            kept_lists: Default::default(),
            image_pipeline_layout,
            clear_view,
            shader_images: HashMap::new(),
            each_shaders: HashMap::new(),
            params_layout,
            shader_names: HashMap::new(),
            shaders3d: HashMap::new(),
            warping: Default::default(),
            smoothing: Default::default(),
            outlined: Default::default(),
            shader_source: serde_json::Value::Null,
            shader_results: HashMap::new(),
            particles: gay_particles::Library::new(),
            vfx_quality: 1.0,
            gpu_particles: gpu_particles_default(&adapter),
            particle_gpu: None,
            uniform_layout,
            time: 0.0,
            uniform,
            lights,
            shadow_map,
            shadow_gpu: None,
            uniform_bind,
            no_sun_map,
            sun_bound: false,
            sun_samp,
            tex_layout,
            sampler,
            textures: Vec::new(),
            by_name: HashMap::new(),
            atlases: HashMap::new(),
            assets: Mounts { own: Box::new(assets), hosted: HashMap::new() },
            fonts: HashMap::new(),
            shapers: HashMap::new(),
            stacks: HashMap::new(),
            glyphs: GlyphAtlas::default(),
            fallback: None,
            font_fallbacks: fonts::Fallbacks::new(),
            font_fallback_key: String::new(),
            hud: Vec::new(),
            hosted: HashMap::new(),
            scaling: Scaling::Fit,
            linear: false,
            linear_sampler,
            wrap_samplers,
            post_targets: Vec::new(),
            post_size: (0, 0),
            layer_pool: Vec::new(),
            layer_next: 0,
            post_cam: default_post_cam(),
            keep_depth: None,
            sun_scene: None,
            post_sun: [0.0; POST_SUN_FLOATS],
            depth_copy: None,
            depth_copy_pipe: None,
            depth_shaders: Default::default(),
            sun_shaders: Default::default(),
            post_sun_shaders: Default::default(),
            bloom_targets: Vec::new(),
            bloom_sizes: Vec::new(),
            three: None,
            meshes: Vec::new(),
            mesh_names: HashMap::new(),
            stale_meshes: HashMap::new(),
            made_meshes: Default::default(),
            rigs: HashMap::new(),
            mesh_textures: HashMap::new(),
            posed: Vec::new(),
            stale_sprites: HashMap::new(),
            last_scale: 1.0,
            timer: None,
            canvases: HashMap::new(),
            spare_slots: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            background: false,
            #[cfg(not(target_arch = "wasm32"))]
            builds_behind: adapter.get_info().backend == wgpu::Backend::Vulkan,
            #[cfg(not(target_arch = "wasm32"))]
            loader: Default::default(),
            net_images: HashMap::new(),
            image_version: 0,
            live: HashMap::new(),
            live_versions: HashMap::new(),
            drawing_canvases: Vec::new(),
            tick: 0,
            canvas_clear: None,
            transparent: false,
            canvas_draws: 0,
            in_frame: false,
        };
        for blend in draw::Blend::ALL {
            gpu.want_pipe(0, Kind::flat(blend));
        }
        gpu.timer = GpuTimer::new(&gpu.device, &gpu.queue);
        gpu.add_texture(draw::ATLAS_W, draw::ATLAS_H, &draw::font_atlas());
        // Texture 1: plain white, what `sample` sees on untextured shapes.
        gpu.add_texture(1, 1, &[255; 4]);
        // Texture 2: TTF glyphs, filled in as text is drawn.
        let n = GLYPH_ATLAS;
        let (id, tex) = gpu.make_texture(n, n, &vec![0; (n * n * 4) as usize], wgpu::TextureUsages::COPY_DST);
        debug_assert_eq!(id, GLYPH_TEXTURE);
        gpu.glyphs.pages.push((id, tex));
        Ok((gpu, adapter))
    }
}
