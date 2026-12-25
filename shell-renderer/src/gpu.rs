//! wgpu 30 presentation backend: same draw list, three instanced
//! pipelines in one pass, painter's order: SDF quads -> icon atlas ->
//! glyphon text. Presents directly to SCTK layer-shell wl_surfaces via
//! a wgpu swapchain (transparent clear; Umbriel blur shows through the
//! 0.76 glass), replacing the wl_shm CPU raster + premultiply copy that
//! made the nested test lag. Offscreen render is the same code path
//! with an opaque wallpaper-stand-in clear, for proofs.
//!
//! Per-frame cost rules (the lag fix):
//! - Icon atlas texture is persistent; rebuilt + re-uploaded only when
//!   the set of raster keys changes, never per frame / per hover.
//! - Shaped text buffers are cached by (text, size, weight, mono,
//!   width, scale); glyphon glyph atlas is persistent per format.
//! - Pipelines are cached per surface format (Bgra8Unorm on Wayland
//!   Vulkan, Rgba8Unorm offscreen).
//! - Instance/uniform buffers are grow-only and reused.
//! - Callers gate on dirty + wl_surface frame callback, so idle cost
//!   is zero and hover magnification is vsync-paced, not poll-paced.
//!
//! Alpha: quads and icons output premultiplied color and blend with
//! PREMULTIPLIED_ALPHA_BLENDING, matching Wayland's premultiplied
//! surface contract. Glyphon blends straight-alpha; text sits on
//! near-opaque glass so the difference is sub-perceptual at edges.

use super::*;
use crate::icons::{pack_atlas, IconCache, IconKey};
use crate::text::TextEngine;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct QuadInstance {
    rect: [f32; 4],
    color: [f32; 4],
    radius: f32,
    params: [f32; 3], // mode (0 box, 1 ring track, 2 ring arc), thickness, progress
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct IconInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    tint: [f32; 4],
    opacity: f32,
    _pad: [f32; 3],
}

struct FormatPipelines {
    quad: wgpu::RenderPipeline,
    icon: wgpu::RenderPipeline,
    atlas: glyphon::TextAtlas,
    text_renderer: glyphon::TextRenderer,
}

struct IconAtlas {
    keys: Vec<IconKey>,
    view: wgpu::TextureView,
    uvs: HashMap<IconKey, [f32; 4]>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct TextKey {
    text: String,
    size_bits: u32,
    weight: u16,
    mono: bool,
    emoji: bool,
    width_bits: u32,
    scale_bits: u32,
    highlight: Option<String>,
}

fn text_key(item: &TextItem, scale: f32) -> TextKey {
    TextKey {
        text: item.text.clone(),
        size_bits: item.size.to_bits(),
        weight: item.weight,
        mono: item.mono,
        emoji: item.emoji,
        width_bits: item.w.to_bits(),
        scale_bits: scale.to_bits(),
        highlight: item.highlight.clone(),
    }
}

/// One layer-shell surface's swapchain state. Owned by shell-ui next to
/// the SCTK LayerSurface; dropped before the wl_surface it targets.
pub struct PresentTarget {
    surface: wgpu::Surface<'static>,
    config: Option<wgpu::SurfaceConfiguration>,
}

impl PresentTarget {
    pub fn new(surface: wgpu::Surface<'static>) -> Self {
        Self { surface, config: None }
    }
    pub fn format(&self) -> Option<wgpu::TextureFormat> {
        self.config.as_ref().map(|c| c.format)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    Presented,
    /// Timeout/occluded: keep dirty, retry on next frame callback.
    Skipped,
    /// Swapchain was outdated/lost and has been reconfigured: retry now.
    Reconfigured,
}

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct GpuRenderer {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    #[allow(dead_code)]
    glyph_cache: glyphon::Cache,
    viewport: glyphon::Viewport,
    formats: HashMap<wgpu::TextureFormat, FormatPipelines>,
    icon_atlas: Option<IconAtlas>,
    sampler: wgpu::Sampler,
    text_cache: HashMap<TextKey, (glyphon::Buffer, f32)>,
    quad_buf: Option<(wgpu::Buffer, usize)>,
    icon_buf: Option<(wgpu::Buffer, usize)>,
    uniform_buf: wgpu::Buffer,
    pub adapter_name: String,
    pub adapter_backend: String,
    pub frames_presented: u64,
    pub atlas_rebuilds: u64,
    pub text_cache_hits: u64,
    pub text_cache_misses: u64,
}

fn wayland_handles(
    display: *mut c_void,
    surface: *mut c_void,
) -> Result<wgpu::SurfaceTargetUnsafe, String> {
    let display = NonNull::new(display).ok_or("null wl_display")?;
    let surface = NonNull::new(surface).ok_or("null wl_surface")?;
    Ok(wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(
            raw_window_handle::WaylandDisplayHandle::new(display).into(),
        ),
        raw_window_handle: raw_window_handle::WaylandWindowHandle::new(surface).into(),
    })
}

impl GpuRenderer {
    /// Offscreen/proof constructor: high-performance adapter first
    /// (RTX 4070 Super), fallback adapter second (llvmpipe on the VM).
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        Self::with_instance(instance, None).map(|(r, _)| r)
    }

    /// Layer-shell constructor: creates the first swapchain surface,
    /// then picks an adapter guaranteed compatible with it. The caller
    /// keeps the returned target next to its SCTK LayerSurface and
    /// must drop it before destroying the wl_surface.
    ///
    /// # Safety
    /// `display`/`surface` must be live wl_display/wl_surface pointers
    /// (system libwayland backend) and outlive every PresentTarget
    /// created from them.
    pub unsafe fn with_wayland_surface(
        display: *mut c_void,
        surface: *mut c_void,
    ) -> Result<(Self, PresentTarget), String> {
        let instance = wgpu::Instance::default();
        let target = wayland_handles(display, surface)?;
        let wgpu_surface = unsafe { instance.create_surface_unsafe(target) }
            .map_err(|e| format!("wgpu create_surface: {e}"))?;
        let (renderer, surface) = Self::with_instance(instance, Some(wgpu_surface))?;
        Ok((renderer, PresentTarget::new(surface.expect("surface passed in"))))
    }

    /// Additional layer-shell surface on the same device.
    ///
    /// # Safety
    /// Same contract as `with_wayland_surface`.
    pub unsafe fn create_wayland_surface(
        &self,
        display: *mut c_void,
        surface: *mut c_void,
    ) -> Result<PresentTarget, String> {
        let target = wayland_handles(display, surface)?;
        let wgpu_surface = unsafe { self.instance.create_surface_unsafe(target) }
            .map_err(|e| format!("wgpu create_surface: {e}"))?;
        Ok(PresentTarget::new(wgpu_surface))
    }

    fn with_instance(
        instance: wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
    ) -> Result<(Self, Option<wgpu::Surface<'static>>), String> {
        let request = |force_fallback: bool| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: force_fallback,
                compatible_surface: surface.as_ref(),
                ..Default::default()
            }))
        };
        let adapter = request(false)
            .or_else(|first| request(true).map_err(|e| format!("{first}; fallback: {e}")))
            .map_err(|e| format!("no wgpu adapter: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor { label: Some("matcha-shell"), ..Default::default() },
        ))
        .map_err(|e| e.to_string())?;
        let glyph_cache = glyphon::Cache::new(&device);
        let viewport = glyphon::Viewport::new(&device, &glyph_cache);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("matcha-icon-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("matcha-uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok((
            Self {
                instance,
                adapter,
                device,
                queue,
                glyph_cache,
                viewport,
                formats: HashMap::new(),
                icon_atlas: None,
                sampler,
                text_cache: HashMap::new(),
                quad_buf: None,
                icon_buf: None,
                uniform_buf,
                adapter_name: info.name,
                adapter_backend: format!("{:?}", info.backend),
                frames_presented: 0,
                atlas_rebuilds: 0,
                text_cache_hits: 0,
                text_cache_misses: 0,
            },
            surface,
        ))
    }

    fn pipelines(&mut self, format: wgpu::TextureFormat) -> &mut FormatPipelines {
        if !self.formats.contains_key(&format) {
            let quad_shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("matcha-sdf"),
                source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
            });
            let quad = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("matcha-quads"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &quad_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<QuadInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32, 3 => Float32x3],
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &quad_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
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
            let icon_shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("matcha-icons"),
                source: wgpu::ShaderSource::Wgsl(ICON_SHADER_WGSL.into()),
            });
            let icon = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("matcha-icon-quads"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &icon_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<IconInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32],
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &icon_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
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
            let mut atlas = glyphon::TextAtlas::new(
                &self.device, &self.queue, &self.glyph_cache, format,
            );
            let text_renderer = glyphon::TextRenderer::new(
                &mut atlas, &self.device, wgpu::MultisampleState::default(), None,
            );
            self.formats.insert(format, FormatPipelines { quad, icon, atlas, text_renderer });
        }
        self.formats.get_mut(&format).expect("just inserted")
    }

    fn write_instances<T: bytemuck::Pod>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        slot: &mut Option<(wgpu::Buffer, usize)>,
        label: &str,
        data: &[T],
    ) {
        let need = data.len().max(1);
        let grow = slot.as_ref().map(|(_, cap)| *cap < need).unwrap_or(true);
        if grow {
            let cap = need.next_power_of_two();
            *slot = Some((
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: (cap * std::mem::size_of::<T>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                cap,
            ));
        }
        if !data.is_empty() {
            queue.write_buffer(&slot.as_ref().unwrap().0, 0, bytemuck::cast_slice(data));
        }
    }

    /// Persistent icon atlas: rebuild only when the key set changes.
    fn ensure_icon_atlas(&mut self, keys: &[IconKey], cache: &mut IconCache) {
        if self.icon_atlas.as_ref().map(|a| a.keys.as_slice()) == Some(keys) {
            return;
        }
        let images: Vec<_> = keys.iter()
            .filter_map(|k| cache.get(k).map(|img| (k.clone(), img)))
            .collect();
        let (atlas_img, uvs) = pack_atlas(&images);
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("matcha-icon-atlas"),
            size: wgpu::Extent3d {
                width: atlas_img.w, height: atlas_img.h, depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex, mip_level: 0,
                origin: Default::default(), aspect: wgpu::TextureAspect::All,
            },
            &atlas_img.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas_img.w * 4),
                rows_per_image: Some(atlas_img.h),
            },
            wgpu::Extent3d {
                width: atlas_img.w, height: atlas_img.h, depth_or_array_layers: 1,
            },
        );
        self.icon_atlas = Some(IconAtlas {
            keys: keys.to_vec(),
            view: tex.create_view(&Default::default()),
            uvs,
        });
        self.atlas_rebuilds += 1;
    }

    fn render_to_view(
        &mut self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        w: u32,
        h: u32,
        surface: &Surface,
        scale: f32,
        cache: &mut IconCache,
        text: &mut TextEngine,
        clear: wgpu::Color,
    ) -> Result<(), String> {
        self.render_pass_to_view(view, format, w, h, surface, scale, cache, text, Some(clear))?;
        for ov in &surface.overlays {
            self.render_pass_to_view(view, format, w, h, ov, scale, cache, text, None)?;
        }
        Ok(())
    }

    fn render_pass_to_view(
        &mut self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        w: u32,
        h: u32,
        surface: &Surface,
        scale: f32,
        cache: &mut IconCache,
        text: &mut TextEngine,
        clear: Option<wgpu::Color>,
    ) -> Result<(), String> {
        // Quads (+ placeholder tiles for icons missing from the cache).
        let mut quads: Vec<QuadInstance> = surface.quads.iter()
            .filter(|q| q.color.3 > 0.0)
            .map(|q| {
                let mode = match q.kind {
                    QuadKind::RingTrack => 1.0,
                    QuadKind::RingArc => 2.0,
                    QuadKind::Rim => 3.0,
                    _ => 0.0,
                };
                QuadInstance {
                    rect: [q.rect.x * scale, q.rect.y * scale, q.rect.w * scale, q.rect.h * scale],
                    color: [q.color.0, q.color.1, q.color.2, q.color.3],
                    radius: q.radius * scale,
                    params: [mode, q.thickness * scale, q.progress],
                }
            })
            .collect();
        let mut keys: Vec<IconKey> = Vec::new();
        for item in &surface.icons {
            let key = IconKey::new(item.path.clone(), item.raster_px(scale));
            if cache.contains(&key) {
                if !keys.contains(&key) { keys.push(key); }
            } else {
                quads.push(QuadInstance {
                    rect: [item.rect.x * scale, item.rect.y * scale,
                           item.rect.w * scale, item.rect.h * scale],
                    color: [0.55, 0.35, 0.35, 0.9],
                    radius: 8.0 * scale,
                    params: [0.0; 3],
                });
            }
        }
        keys.sort_by(|a, b| a.path.cmp(&b.path).then(a.px.cmp(&b.px)));
        self.ensure_icon_atlas(&keys, cache);

        // Shared painter order with CPU: z first (tray overlay badge
        // over its app icon), then smallest first (dock magnification).
        let order = crate::icon_draw_order(&surface.icons);
        let icon_instances: Vec<IconInstance> = {
            let atlas = self.icon_atlas.as_ref().expect("ensured");
            order.iter()
                .filter_map(|&idx| {
                    let item = &surface.icons[idx];
                    let key = IconKey::new(item.path.clone(), item.raster_px(scale));
                    let uv = atlas.uvs.get(&key)?;
                    Some(IconInstance {
                        rect: [item.rect.x * scale, item.rect.y * scale,
                               item.rect.w * scale, item.rect.h * scale],
                        uv: *uv,
                        tint: match item.tint {
                            Some(t) => [t.0, t.1, t.2, 1.0],
                            None => [1.0, 1.0, 1.0, 0.0],
                        },
                        opacity: item.opacity.clamp(0.0, 1.0),
                        _pad: [0.0; 3],
                    })
                })
                .collect()
        };

        // Shaped-text cache: shape once per (text, style, emoji, scale).
        let mut text_keys: Vec<TextKey> = Vec::with_capacity(surface.texts.len());
        for item in &surface.texts {
            let key = text_key(item, scale);
            if self.text_cache.contains_key(&key) {
                self.text_cache_hits += 1;
            } else {
                self.text_cache_misses += 1;
                if self.text_cache.len() > 1024 { crate::evict_half(&mut self.text_cache); }
                let buf = text.shape(item, scale);
                let line_w = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
                self.text_cache.insert(key.clone(), (buf, line_w));
            }
            text_keys.push(key);
        }

        self.queue.write_buffer(
            &self.uniform_buf, 0,
            bytemuck::cast_slice(&[w as f32, h as f32, 0.0, 0.0]),
        );
        Self::write_instances(&self.device, &self.queue, &mut self.quad_buf,
                              "quad-instances", &quads);
        Self::write_instances(&self.device, &self.queue, &mut self.icon_buf,
                              "icon-instances", &icon_instances);

        self.viewport.update(&self.queue, glyphon::Resolution { width: w, height: h });
        // Split borrows: pipelines/atlas vs text cache vs viewport.
        let Self { device, queue, viewport, formats, icon_atlas, sampler,
                   text_cache, quad_buf, icon_buf, uniform_buf, .. } = self;
        let pipes = formats.get_mut(&format).expect("pipelines ensured by caller");
        pipes.text_renderer.prepare(
            device, queue, &mut text.font_system, &mut pipes.atlas, viewport,
            surface.texts.iter().zip(&text_keys).map(|(item, key)| {
                let (buf, line_w) = &text_cache[key];
                let left = if item.align_right {
                    (item.x + item.w) * scale - line_w
                } else if item.align_center {
                    item.x * scale + (item.w * scale - line_w) / 2.0
                } else {
                    item.x * scale
                };
                let c = item.color;
                let (left_b, top_b, right_b, bottom_b) =
                    crate::text_clip_bounds(item.clip, scale, w, h);
                glyphon::TextArea {
                    buffer: buf,
                    left,
                    top: item.y * scale,
                    scale: 1.0,
                    bounds: glyphon::TextBounds {
                        left: left_b, top: top_b, right: right_b, bottom: bottom_b,
                    },
                    default_color: glyphon::Color::rgba(
                        (c.0 * 255.0) as u8, (c.1 * 255.0) as u8,
                        (c.2 * 255.0) as u8, (c.3 * 255.0) as u8,
                    ),
                    custom_glyphs: &[],
                }
            }),
            &mut text.swash,
        )
        .map_err(|e| format!("glyphon prepare: {e:?}"))?;

        let quad_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipes.quad.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0, resource: uniform_buf.as_entire_binding(),
            }],
        });
        let icon_bind = icon_atlas.as_ref().map(|atlas| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipes.icon.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0, resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&atlas.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        });

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("matcha-chrome"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: match clear {
                            Some(c) => wgpu::LoadOp::Clear(c),
                            None => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if !quads.is_empty() {
                pass.set_pipeline(&pipes.quad);
                pass.set_bind_group(0, &quad_bind, &[]);
                pass.set_vertex_buffer(0, quad_buf.as_ref().unwrap().0.slice(..));
                pass.draw(0..6, 0..quads.len() as u32);
            }
            if !icon_instances.is_empty() {
                if let Some(bind) = &icon_bind {
                    pass.set_pipeline(&pipes.icon);
                    pass.set_bind_group(0, bind, &[]);
                    pass.set_vertex_buffer(0, icon_buf.as_ref().unwrap().0.slice(..));
                    pass.draw(0..6, 0..icon_instances.len() as u32);
                }
            }
            pipes.text_renderer
                .render(&pipes.atlas, viewport, &mut pass)
                .map_err(|e| format!("glyphon render: {e:?}"))?;
        }
        queue.submit([enc.finish()]);
        // Trim after submit, never between prepare and render.
        pipes.atlas.trim();
        Ok(())
    }

    fn configure(
        &self,
        target: &mut PresentTarget,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let caps = target.surface.get_capabilities(&self.adapter);
        // Non-sRGB formats only: colors are authored as sRGB values and
        // written raw, exactly like the SHM path. Prefer BGRA (Wayland
        // Vulkan native), then RGBA.
        let format = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
            .into_iter()
            .find(|f| caps.formats.contains(f))
            .or_else(|| caps.formats.first().copied())
            .ok_or("surface reports no formats")?;
        let alpha_mode = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
            wgpu::CompositeAlphaMode::Inherit,
            wgpu::CompositeAlphaMode::Opaque,
        ]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))
        .unwrap_or(wgpu::CompositeAlphaMode::Opaque);
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes.first().copied().unwrap_or(wgpu::PresentMode::Fifo)
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        target.surface.configure(&self.device, &config);
        target.config = Some(config);
        Ok(())
    }

    /// Present one dirty frame to a layer-shell surface. Transparent
    /// clear: glass alpha composites over Umbriel's blurred wallpaper.
    /// Caller requests the wl_surface frame callback before calling
    /// (present commits) and only calls when dirty + frame-ready.
    pub fn present(
        &mut self,
        target: &mut PresentTarget,
        surface: &Surface,
        scale: f32,
        cache: &mut IconCache,
        text: &mut TextEngine,
    ) -> Result<PresentOutcome, String> {
        let (w, h) = surface.buffer_size(scale);
        let stale = target.config.as_ref()
            .map(|c| c.width != w || c.height != h)
            .unwrap_or(true);
        if stale {
            self.configure(target, w, h)?;
        }
        let format = target.format().expect("configured");
        self.pipelines(format);
        let frame = match target.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(PresentOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Lost => {
                self.configure(target, w, h)?;
                return Ok(PresentOutcome::Reconfigured);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("wgpu surface validation error".into());
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.render_to_view(
            &view, format, w, h, surface, scale, cache, text,
            wgpu::Color::TRANSPARENT,
        )?;
        self.queue.present(frame);
        self.frames_presented += 1;
        Ok(PresentOutcome::Presented)
    }

    /// Render a surface offscreen at fractional scale, read back RGBA.
    /// Same pipelines/caches as presentation; opaque clear is the
    /// wallpaper stand-in for proofs.
    pub fn render_offscreen(
        &mut self,
        surface: &Surface,
        scale: f32,
        cache: &mut IconCache,
        text: &mut TextEngine,
    ) -> Result<crate::cpu::Image, String> {
        let (w, h) = surface.buffer_size(scale);
        self.pipelines(OFFSCREEN_FORMAT);
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("matcha-offscreen"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.render_to_view(
            &view, OFFSCREEN_FORMAT, w, h, surface, scale, cache, text,
            wgpu::Color { r: 0.36, g: 0.46, b: 0.58, a: 1.0 },
        )?;

        let padded_row = (w * 4).div_ceil(256) * 256;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_row * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_frame_reuses_atlas_and_shaped_text() {
        let Ok(mut r) = GpuRenderer::new() else {
            eprintln!("no wgpu adapter here; cache test skipped");
            return;
        };
        let mut s = Surface { logical_size: (400.0, 120.0), ..Default::default() };
        s.quads.push(Quad::new(Rect::new(0.0, 0.0, 400.0, 120.0), 16.0,
                               glass_color(false), QuadKind::Glass));
        s.texts.push(TextItem::new(80.0, 40.0, 300.0, "Matcha Shell", 16.0,
                                   crate::text::primary()));
        s.icons.push(IconItem::new(Rect::new(16.0, 36.0, 48.0, 48.0),
                                   crate::scene::owned_icon("launcher.svg")));
        let mut cache = IconCache::default();
        let mut text = TextEngine::new();
        for e in cpu::prewarm_surface(&s, 1.0, &mut cache) { eprintln!("icon: {e}"); }
        let img = r.render_offscreen(&s, 1.0, &mut cache, &mut text).expect("frame 1");
        assert_eq!((img.w, img.h), (400, 120));
        assert_eq!(r.atlas_rebuilds, 1);
        let misses = r.text_cache_misses;
        let img = r.render_offscreen(&s, 1.0, &mut cache, &mut text).expect("frame 2");
        assert_eq!((img.w, img.h), (400, 120));
        assert_eq!(r.atlas_rebuilds, 1, "atlas must not rebuild per frame");
        assert_eq!(r.text_cache_misses, misses, "text must not re-shape per frame");
        assert!(r.text_cache_hits > 0);
    }

    #[test]
    fn gpu_tray_overlay_badge_draws_over_app_icon() {
        let Ok(mut r) = GpuRenderer::new() else {
            eprintln!("no wgpu adapter here; gpu overlay test skipped");
            return;
        };
        // Synthetic tray fixture: opaque red 18px app icon, opaque
        // green 9px overlay badge (z=1) at its bottom-right corner.
        let mut cache = IconCache::default();
        let solid = |px: u32, rgba: [u8; 4]| crate::icons::RgbaImage {
            w: px, h: px, rgba: rgba.repeat((px * px) as usize),
        };
        cache.insert(IconKey::new("tray-app", 18), solid(18, [220, 30, 30, 255]));
        cache.insert(IconKey::new("tray-badge", 9), solid(9, [30, 220, 30, 255]));
        let mut s = Surface { logical_size: (40.0, 40.0), ..Default::default() };
        s.icons.push(IconItem::new(Rect::new(4.0, 4.0, 18.0, 18.0), "tray-app"));
        s.icons.push(
            IconItem::new(Rect::new(14.0, 14.0, 9.0, 9.0), "tray-badge").z(1));
        let mut text = TextEngine::new();
        let img = r.render_offscreen(&s, 1.0, &mut cache, &mut text)
            .expect("overlay frame");
        let px = |x: u32, y: u32| {
            let i = ((y * img.w + x) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
        };
        // Overlap pixel must be badge green, not app red.
        let overlap = px(18, 18);
        assert!(overlap[1] > 150 && overlap[0] < 100,
                "badge covered by app icon on GPU path: {overlap:?}");
        // App-only pixel stays red.
        let app = px(8, 8);
        assert!(app[0] > 150 && app[1] < 100, "app icon pixel {app:?}");
    }

    #[test]
    fn text_key_separates_emoji_and_plain_modes() {
        let plain = TextItem::new(0.0, 0.0, 80.0, "☀", 24.0, crate::text::primary());
        let emo = plain.clone().emoji();
        assert_ne!(text_key(&plain, 1.0), text_key(&emo, 1.0), "emoji flag must participate in cache key");
        let mut map = HashMap::new();
        map.insert(text_key(&plain, 1.0), "plain");
        map.insert(text_key(&emo, 1.0), "emoji");
        assert_eq!(map.len(), 2);
        assert_eq!(map[&text_key(&plain, 1.0)], "plain");
        assert_eq!(map[&text_key(&emo, 1.0)], "emoji");
    }

    #[test]
    fn gpu_text_cache_misses_both_insertion_orders_for_emoji() {
        for first_is_emoji in [false, true] {
            let Ok(mut r) = GpuRenderer::new() else {
                eprintln!("no wgpu adapter here; gpu emoji insertion-order test skipped");
                return;
            };
            let mut cache = IconCache::default();
            let mut text = TextEngine::new();
            let plain = TextItem::new(8.0, 8.0, 80.0, "☀", 24.0, crate::text::primary());
            let emo = plain.clone().emoji();
            let (first, second) = if first_is_emoji { (emo, plain) } else { (plain, emo) };
            let mut s1 = Surface { logical_size: (120.0, 60.0), ..Default::default() };
            s1.texts.push(first);
            let _ = r.render_offscreen(&s1, 1.0, &mut cache, &mut text).expect("frame 1");
            assert_eq!(r.text_cache_misses, 1);
            let mut s2 = Surface { logical_size: (120.0, 60.0), ..Default::default() };
            s2.texts.push(second);
            let _ = r.render_offscreen(&s2, 1.0, &mut cache, &mut text).expect("frame 2");
            assert_eq!(r.text_cache_misses, 2, "second font mode must miss cache (first_is_emoji={first_is_emoji})");
            assert_eq!(r.text_cache_hits, 0);
        }
    }
}
