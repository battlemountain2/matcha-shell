//! wgpu 30 offscreen backend: same draw list, three instanced pipelines
//! in one pass, painter's order: SDF quads -> icon atlas -> glyphon text.
//! On matcha this becomes the layer-shell surface renderer (SCTK presents
//! the swapchain; pipelines/shaders/draw list unchanged, clear becomes
//! transparent there — the opaque wallpaper clear is proof-only).
//! Adapter strategy: high-performance first (RTX 4070 Super), fallback
//! adapter second (llvmpipe) so VM/headless proof still runs.
//!
//! Text: cosmic-text buffers shaped at physical size (logical * scale),
//! glyphon TextArea scale 1.0 — glyphs rasterize at device px, never
//! upscaled. Icon atlas rebuilt per proof frame from the prewarmed cache;
//! production keeps a persistent atlas keyed like the cache.

use super::*;
use crate::icons::{pack_atlas, IconCache, IconKey};
use crate::text::TextEngine;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct QuadInstance {
    rect: [f32; 4], // physical px
    color: [f32; 4],
    radius: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct IconInstance {
    rect: [f32; 4], // physical px
    uv: [f32; 4],
    tint: [f32; 4], // rgb + 1.0 tinted / 0.0 untouched
}

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    quad_pipeline: wgpu::RenderPipeline,
    icon_pipeline: wgpu::RenderPipeline,
    // Persistent text state: caches must survive frames (glyphon audit).
    // Kept alive: atlas/viewport bind groups reference its shader/sampler.
    #[allow(dead_code)]
    glyph_cache: glyphon::Cache,
    viewport: glyphon::Viewport,
    atlas: glyphon::TextAtlas,
    text_renderer: glyphon::TextRenderer,
    pub adapter_name: String,
    pub adapter_backend: String,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl GpuRenderer {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: None,
                ..Default::default()
            },
        ))
        .or_else(|first_err| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: true,
                compatible_surface: None,
                ..Default::default()
            }))
            .map_err(|e| format!("no wgpu adapter: {first_err}; fallback: {e}"))
        })?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor { label: Some("matcha-shell"), ..Default::default() },
        ))
        .map_err(|e| e.to_string())?;

        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("matcha-sdf"),
            source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
        });
        let quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("matcha-quads"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let icon_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("matcha-icons"),
            source: wgpu::ShaderSource::Wgsl(ICON_SHADER_WGSL.into()),
        });
        let icon_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("matcha-icon-quads"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &icon_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<IconInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &icon_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let glyph_cache = glyphon::Cache::new(&device);
        let viewport = glyphon::Viewport::new(&device, &glyph_cache);
        let mut atlas = glyphon::TextAtlas::new(&device, &queue, &glyph_cache, FORMAT);
        let text_renderer = glyphon::TextRenderer::new(
            &mut atlas, &device, wgpu::MultisampleState::default(), None,
        );

        Ok(Self {
            device, queue, quad_pipeline, icon_pipeline,
            glyph_cache, viewport, atlas, text_renderer,
            adapter_name: info.name,
            adapter_backend: format!("{:?}", info.backend),
        })
    }

    fn uniform_bind(&self, pipeline: &wgpu::RenderPipeline, w: u32, h: u32) -> wgpu::BindGroup {
        let uniform = [w as f32, h as f32, 0.0, 0.0];
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"), size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&uniform));
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0, resource: buf.as_entire_binding(),
            }],
        })
    }

    fn instance_buffer<T: bytemuck::Pod>(&self, label: &str, data: &[T]) -> wgpu::Buffer {
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (data.len().max(1) * std::mem::size_of::<T>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !data.is_empty() {
            self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(data));
        }
        buf
    }

    /// Render a surface offscreen at fractional scale, read back RGBA.
    /// Icons come from the prewarmed cache; text shapes at physical px.
    pub fn render_offscreen(
        &mut self,
        surface: &Surface,
        scale: f32,
        cache: &mut IconCache,
        text: &mut TextEngine,
    ) -> Result<crate::cpu::Image, String> {
        let (w, h) = surface.buffer_size(scale);
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("matcha-offscreen"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());

        // --- quads ---
        let mut quads: Vec<QuadInstance> = surface.quads.iter()
            .filter(|q| q.color.3 > 0.0)
            .map(|q| QuadInstance {
                rect: [q.rect.x * scale, q.rect.y * scale, q.rect.w * scale, q.rect.h * scale],
                color: [q.color.0, q.color.1, q.color.2, q.color.3],
                radius: q.radius * scale,
                _pad: [0.0; 3],
            })
            .collect();
        // Missing icons get the same visible placeholder tile as CPU.
        for item in &surface.icons {
            let key = IconKey::new(item.path.clone(), item.raster_px(scale));
            if !cache.contains(&key) {
                quads.push(QuadInstance {
                    rect: [item.rect.x * scale, item.rect.y * scale,
                           item.rect.w * scale, item.rect.h * scale],
                    color: [0.55, 0.35, 0.35, 0.9],
                    radius: 8.0 * scale,
                    _pad: [0.0; 3],
                });
            }
        }
        let quad_buf = self.instance_buffer("quad-instances", &quads);
        let quad_bind = self.uniform_bind(&self.quad_pipeline, w, h);

        // --- icons: pack prewarmed rasters into one atlas ---
        let mut keys: Vec<IconKey> = Vec::new();
        for item in &surface.icons {
            let key = IconKey::new(item.path.clone(), item.raster_px(scale));
            if !keys.contains(&key) { keys.push(key); }
        }
        let images: Vec<_> = keys.iter()
            .filter_map(|k| cache.get(k).map(|img| (k.clone(), img)))
            .collect();
        let (atlas_img, uvs) = pack_atlas(&images);
        let atlas_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("matcha-icon-atlas"),
            size: wgpu::Extent3d { width: atlas_img.w, height: atlas_img.h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_tex, mip_level: 0,
                origin: Default::default(), aspect: wgpu::TextureAspect::All,
            },
            &atlas_img.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas_img.w * 4),
                rows_per_image: Some(atlas_img.h),
            },
            wgpu::Extent3d { width: atlas_img.w, height: atlas_img.h, depth_or_array_layers: 1 },
        );
        let atlas_view = atlas_tex.create_view(&Default::default());
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("matcha-icon-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // Smallest first: magnified dock icon draws last, wins overlaps.
        let mut order: Vec<usize> = (0..surface.icons.len()).collect();
        order.sort_by(|&a, &b| surface.icons[a].rect.w
            .partial_cmp(&surface.icons[b].rect.w).unwrap_or(std::cmp::Ordering::Equal));
        let icon_instances: Vec<IconInstance> = order.iter()
            .filter_map(|&idx| {
                let item = &surface.icons[idx];
                let key = IconKey::new(item.path.clone(), item.raster_px(scale));
                let uv = uvs.get(&key)?;
                Some(IconInstance {
                    rect: [item.rect.x * scale, item.rect.y * scale,
                           item.rect.w * scale, item.rect.h * scale],
                    uv: *uv,
                    tint: match item.tint {
                        Some(t) => [t.0, t.1, t.2, 1.0],
                        None => [1.0, 1.0, 1.0, 0.0],
                    },
                })
            })
            .collect();
        let icon_buf = self.instance_buffer("icon-instances", &icon_instances);
        let icon_uniform = [w as f32, h as f32, 0.0, 0.0];
        let icon_uni_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("icon-uniforms"), size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&icon_uni_buf, 0, bytemuck::cast_slice(&icon_uniform));
        let icon_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.icon_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: icon_uni_buf.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        // --- text: shape at physical px, glyphon scale 1.0 ---
        let buffers: Vec<(glyphon::Buffer, f32, f32, glyphon::Color)> = surface.texts.iter()
            .map(|item| {
                let buf = text.shape(item, scale);
                let line_w = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
                let left = if item.align_right {
                    (item.x + item.w) * scale - line_w
                } else if item.align_center {
                    item.x * scale + (item.w * scale - line_w) / 2.0
                } else {
                    item.x * scale
                };
                let c = item.color;
                let color = glyphon::Color::rgba(
                    (c.0 * 255.0) as u8, (c.1 * 255.0) as u8,
                    (c.2 * 255.0) as u8, (c.3 * 255.0) as u8,
                );
                (buf, left, item.y * scale, color)
            })
            .collect();
        self.viewport.update(&self.queue, glyphon::Resolution { width: w, height: h });
        self.text_renderer.prepare(
            &self.device,
            &self.queue,
            &mut text.font_system,
            &mut self.atlas,
            &self.viewport,
            buffers.iter().map(|(buf, left, top, color)| glyphon::TextArea {
                buffer: buf,
                left: *left,
                top: *top,
                scale: 1.0,
                bounds: glyphon::TextBounds {
                    left: 0, top: 0, right: w as i32, bottom: h as i32,
                },
                default_color: *color,
                custom_glyphs: &[],
            }),
            &mut text.swash,
        )
        .map_err(|e| format!("glyphon prepare: {e:?}"))?;

        // --- one pass: quads -> icons -> text ---
        let padded_row = (w * 4).div_ceil(256) * 256;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_row * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("matcha-chrome"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Proof-only wallpaper stand-in; production clear
                        // is transparent (compositor shows through glass).
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.36, g: 0.46, b: 0.58, a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.quad_pipeline);
            pass.set_bind_group(0, &quad_bind, &[]);
            pass.set_vertex_buffer(0, quad_buf.slice(..));
            pass.draw(0..6, 0..quads.len() as u32);

            if !icon_instances.is_empty() {
                pass.set_pipeline(&self.icon_pipeline);
                pass.set_bind_group(0, &icon_bind, &[]);
                pass.set_vertex_buffer(0, icon_buf.slice(..));
                pass.draw(0..6, 0..icon_instances.len() as u32);
            }

            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .map_err(|e| format!("glyphon render: {e:?}"))?;
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex, mip_level: 0,
                origin: Default::default(), aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        // Trim after submit, never between prepare and render.
        self.atlas.trim();

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("device poll: {e:?}"))?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let start = (row * padded_row) as usize;
            rgba.extend_from_slice(&data[start..start + (w * 4) as usize]);
        }
        drop(data);
        readback.unmap();
        Ok(crate::cpu::Image { w, h, rgba })
    }
}
