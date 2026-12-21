//! GPU-accelerated `wgpu` viewport renderer integrated directly with `egui` via `CallbackTrait`.
//!
//! Features:
//! - Asynchronous background `sc-gpu-upload` worker thread so creating textures and calling
//!   `queue.write_texture` for 3200px / 60MP frames NEVER stalls the UI render pass
//! - Byte-budgeted VRAM LRU texture cache (512 MB cap) so flipping between recent/prefetched
//!   photos is 0 ms while safely bounding GPU memory across multi-folder 61 MP sessions
//! - Real-time WGSL shader effects (EV exposure trim, highlight/shadow clipping, focus peaking)
//! - Dynamic sampler switching (Linear filtering for fit/zoom-out, Nearest pixel grid at >=250% zoom)

use bytemuck::{Pod, Zeroable};
use crossbeam_channel::{Sender, unbounded};
use eframe::egui;
use eframe::egui_wgpu::{self, Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use lru::LruCache;
use parking_lot::Mutex;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Hard VRAM cap for main/compare textures (512 MB ≈ ~18 3200px previews or 2 full 61 MP frames).
pub const MAX_MAIN_VRAM_BYTES: usize = 512 * 1024 * 1024;

/// Uniquely identifies an uploaded GPU image frame in VRAM.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GpuImageKey {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub is_preview_fallback: bool,
}

impl GpuImageKey {
    pub fn vram_bytes(&self) -> usize {
        (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(4)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InspectionSettings {
    pub exposure_ev: f32,
    pub show_clipping: bool,
    pub focus_peaking: bool,
    pub checkerboard_alpha: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShaderUniforms {
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    tex_size: [f32; 2],
    exposure_ev: f32,
    flags: u32,
    pad: [f32; 4],
}

struct CachedGpuTexture {
    _texture: wgpu::Texture,
    bind_group_linear: wgpu::BindGroup,
    bind_group_nearest: wgpu::BindGroup,
    bytes: usize,
}

struct VramTextureCache {
    lru: LruCache<GpuImageKey, CachedGpuTexture>,
    current_bytes: usize,
    max_bytes: usize,
}

impl VramTextureCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            lru: LruCache::new(NonZeroUsize::new(64).expect("non-zero")),
            current_bytes: 0,
            max_bytes,
        }
    }

    fn contains(&self, key: &GpuImageKey) -> bool {
        self.lru.contains(key)
    }

    fn get(&mut self, key: &GpuImageKey) -> Option<&CachedGpuTexture> {
        self.lru.get(key)
    }

    fn put(&mut self, key: GpuImageKey, tex: CachedGpuTexture) {
        if let Some(prev) = self.lru.pop(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(prev.bytes);
        }
        // Always allow at least one texture even if it is a single huge 61 MP frame.
        while !self.lru.is_empty() && self.current_bytes + tex.bytes > self.max_bytes {
            if let Some((_, evicted)) = self.lru.pop_lru() {
                self.current_bytes = self.current_bytes.saturating_sub(evicted.bytes);
            } else {
                break;
            }
        }
        self.current_bytes += tex.bytes;
        if let Some((_, displaced)) = self.lru.push(key, tex) {
            self.current_bytes = self.current_bytes.saturating_sub(displaced.bytes);
        }
    }

    fn remove_matching_path(&mut self, path: &PathBuf) {
        let keys: Vec<GpuImageKey> = self
            .lru
            .iter()
            .filter_map(|(k, _)| {
                if &k.path == path {
                    Some(k.clone())
                } else {
                    None
                }
            })
            .collect();
        for k in keys {
            if let Some(removed) = self.lru.pop(&k) {
                self.current_bytes = self.current_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

struct SlotUniform {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

enum UploadMsg {
    Upload {
        key: GpuImageKey,
        rgba: Arc<Vec<u8>>,
    },
    Shutdown,
}

/// Thread-safe handle allowing background decoder workers to pre-upload textures directly to VRAM.
#[derive(Clone)]
pub struct GpuUploaderHandle {
    tx: Sender<UploadMsg>,
    textures: Arc<Mutex<VramTextureCache>>,
    in_flight: Arc<Mutex<HashSet<GpuImageKey>>>,
    vram_bytes_mirror: Arc<AtomicUsize>,
    max_texture_dim: u32,
}

impl GpuUploaderHandle {
    /// Queues an RGBA frame for asynchronous GPU texture creation and `queue.write_texture` upload.
    pub fn enqueue_upload(&self, key: GpuImageKey, rgba: Arc<Vec<u8>>) {
        if key.width == 0
            || key.height == 0
            || key.width > self.max_texture_dim
            || key.height > self.max_texture_dim
            || rgba.len() < key.vram_bytes()
        {
            return;
        }
        if self.textures.lock().contains(&key) {
            return;
        }
        if !self.in_flight.lock().insert(key.clone()) {
            return;
        }
        let _ = self.tx.send(UploadMsg::Upload { key, rgba });
    }

    pub fn current_vram_bytes(&self) -> usize {
        self.vram_bytes_mirror.load(Ordering::Relaxed)
    }

    pub fn max_vram_bytes(&self) -> usize {
        MAX_MAIN_VRAM_BYTES
    }
}

/// Shared GPU pipeline & VRAM texture cache registered in `egui_wgpu::CallbackResources`.
pub struct GpuViewportState {
    pipeline: wgpu::RenderPipeline,
    uniform_bgl: wgpu::BindGroupLayout,
    texture_bgl: wgpu::BindGroupLayout,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    textures: Arc<Mutex<VramTextureCache>>,
    in_flight: Arc<Mutex<HashSet<GpuImageKey>>>,
    vram_bytes_mirror: Arc<AtomicUsize>,
    slots: Mutex<HashMap<usize, SlotUniform>>,
    uploader: GpuUploaderHandle,
    max_texture_dim: u32,
    adapter_name: String,
    backend_name: String,
}

impl GpuViewportState {
    pub fn init(render_state: &egui_wgpu::RenderState, egui_ctx: egui::Context) {
        let state = Self::build(
            &render_state.device,
            &render_state.queue,
            render_state.target_format,
            render_state.adapter.get_info(),
            egui_ctx,
        );
        render_state
            .renderer
            .write()
            .callback_resources
            .insert(state);
    }

    pub fn init_into_renderer(
        renderer: &mut egui_wgpu::Renderer,
        render_state: &egui_wgpu::RenderState,
        target_format: wgpu::TextureFormat,
        egui_ctx: egui::Context,
    ) {
        let state = Self::build(
            &render_state.device,
            &render_state.queue,
            target_format,
            render_state.adapter.get_info(),
            egui_ctx,
        );
        renderer.callback_resources.insert(state);
    }

    fn build(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        info: wgpu::AdapterInfo,
        egui_ctx: egui::Context,
    ) -> Self {
        let max_texture_dim = device.limits().max_texture_dimension_2d;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rawsuite_pick_viewport_shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("shader_viewport.wgsl"))),
        });

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rawsuite_pick_uniform_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<ShaderUniforms>() as u64),
                },
                count: None,
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rawsuite_pick_texture_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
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

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rawsuite_pick_viewport_pipeline_layout"),
            bind_group_layouts: &[Some(&uniform_bgl), Some(&texture_bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rawsuite_pick_viewport_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rawsuite_pick_linear_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rawsuite_pick_nearest_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let textures = Arc::new(Mutex::new(VramTextureCache::new(MAX_MAIN_VRAM_BYTES)));
        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let vram_bytes_mirror = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = unbounded::<UploadMsg>();

        let uploader = GpuUploaderHandle {
            tx,
            textures: Arc::clone(&textures),
            in_flight: Arc::clone(&in_flight),
            vram_bytes_mirror: Arc::clone(&vram_bytes_mirror),
            max_texture_dim,
        };

        // Dedicated background GPU texture uploader thread: performs `create_texture` +
        // `queue.write_texture` outside the UI render pass and outside cache mutex locks.
        {
            let bg_device = device.clone();
            let bg_queue = queue.clone();
            let bg_bgl = texture_bgl.clone();
            let bg_lin = sampler_linear.clone();
            let bg_near = sampler_nearest.clone();
            let bg_cache = Arc::clone(&textures);
            let bg_inflight = Arc::clone(&in_flight);
            let bg_mirror = Arc::clone(&vram_bytes_mirror);

            std::thread::Builder::new()
                .name("sc-gpu-upload".to_string())
                .spawn(move || {
                    while let Ok(msg) = rx.recv() {
                        match msg {
                            UploadMsg::Shutdown => break,
                            UploadMsg::Upload { key, rgba } => {
                                let already = bg_cache.lock().contains(&key);
                                if !already
                                    && let Some(tex) = build_gpu_texture(
                                        &bg_device, &bg_queue, &bg_bgl, &bg_lin, &bg_near, &key,
                                        &rgba,
                                    ) {
                                        let mut guard = bg_cache.lock();
                                        guard.put(key.clone(), tex);
                                        bg_mirror.store(guard.current_bytes, Ordering::Relaxed);
                                        egui_ctx.request_repaint();
                                    }
                                bg_inflight.lock().remove(&key);
                            }
                        }
                    }
                })
                .expect("spawn gpu uploader");
        }

        Self {
            pipeline,
            uniform_bgl,
            texture_bgl,
            sampler_linear,
            sampler_nearest,
            textures,
            in_flight,
            vram_bytes_mirror,
            slots: Mutex::new(HashMap::new()),
            uploader,
            max_texture_dim,
            adapter_name: info.name,
            backend_name: format!("{:?}", info.backend),
        }
    }

    pub fn uploader_handle(&self) -> GpuUploaderHandle {
        self.uploader.clone()
    }

    pub fn gpu_summary(&self) -> String {
        format!(
            "{} · {} (Max {} px)",
            self.adapter_name, self.backend_name, self.max_texture_dim
        )
    }

    pub fn max_texture_dim(&self) -> u32 {
        self.max_texture_dim
    }

    pub fn evict_path(&self, path: &PathBuf) {
        let mut cache = self.textures.lock();
        cache.remove_matching_path(path);
        self.vram_bytes_mirror
            .store(cache.current_bytes, Ordering::Relaxed);
    }

    fn ensure_or_enqueue(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &GpuImageKey,
        rgba: &Arc<Vec<u8>>,
    ) {
        if self.textures.lock().contains(key) {
            return;
        }
        if key.width == 0
            || key.height == 0
            || key.width > self.max_texture_dim
            || key.height > self.max_texture_dim
            || rgba.len() < key.vram_bytes()
        {
            return;
        }

        if key.is_preview_fallback {
            if let Some(tex) = build_gpu_texture(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler_linear,
                &self.sampler_nearest,
                key,
                rgba,
            ) {
                let mut cache = self.textures.lock();
                cache.put(key.clone(), tex);
                self.vram_bytes_mirror
                    .store(cache.current_bytes, Ordering::Relaxed);
            }
        } else if !self.in_flight.lock().contains(key) {
            self.uploader.enqueue_upload(key.clone(), Arc::clone(rgba));
        }
    }

    fn update_slot_uniforms(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        slot_id: usize,
        uniforms: &ShaderUniforms,
    ) {
        let mut slots = self.slots.lock();
        let entry = slots.entry(slot_id).or_insert_with(|| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rawsuite_pick_slot_uniform_buf"),
                size: std::mem::size_of::<ShaderUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rawsuite_pick_slot_uniform_bg"),
                layout: &self.uniform_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            SlotUniform { buffer, bind_group }
        });
        queue.write_buffer(&entry.buffer, 0, bytemuck::bytes_of(uniforms));
    }
}

impl Drop for GpuViewportState {
    fn drop(&mut self) {
        let _ = self.uploader.tx.send(UploadMsg::Shutdown);
    }
}

fn build_gpu_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture_bgl: &wgpu::BindGroupLayout,
    sampler_linear: &wgpu::Sampler,
    sampler_nearest: &wgpu::Sampler,
    key: &GpuImageKey,
    rgba: &[u8],
) -> Option<CachedGpuTexture> {
    let expected = key.vram_bytes();
    if rgba.len() < expected || expected == 0 {
        return None;
    }
    let size = wgpu::Extent3d {
        width: key.width,
        height: key.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rawsuite_pick_image_tex"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba[..expected],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(key.width * 4),
            rows_per_image: Some(key.height),
        },
        size,
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group_linear = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rawsuite_pick_tex_bg_linear"),
        layout: texture_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler_linear),
            },
        ],
    });
    let bind_group_nearest = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rawsuite_pick_tex_bg_nearest"),
        layout: texture_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler_nearest),
            },
        ],
    });

    Some(CachedGpuTexture {
        _texture: texture,
        bind_group_linear,
        bind_group_nearest,
        bytes: expected,
    })
}

/// Draw payload passed per viewport widget each frame.
pub struct ViewportPaintCallback {
    pub slot_id: usize,
    pub viewport_size: egui::Vec2,
    pub key: GpuImageKey,
    pub rgba: Arc<Vec<u8>>,
    pub zoom: f32,
    pub pan_norm: egui::Vec2,
    pub inspection: InspectionSettings,
    pub split_clip_x: Option<(f32, f32)>,
}

impl ViewportPaintCallback {
    pub fn into_paint_callback(rect: egui::Rect, payload: Self) -> egui::PaintCallback {
        Callback::new_paint_callback(rect, payload)
    }

    fn compute_uniforms(&self) -> ShaderUniforms {
        let vp_w = self.viewport_size.x.max(1.0);
        let vp_h = self.viewport_size.y.max(1.0);
        let img_w = self.key.width.max(1) as f32;
        let img_h = self.key.height.max(1) as f32;

        let fit_scale = (vp_w / img_w).min(vp_h / img_h);
        let draw_w = img_w * fit_scale * self.zoom;
        let draw_h = img_h * fit_scale * self.zoom;

        let uv_scale = [draw_w / vp_w, draw_h / vp_h];
        let uv_offset = [
            0.5 - uv_scale[0] * 0.5 + self.pan_norm.x,
            0.5 - uv_scale[1] * 0.5 + self.pan_norm.y,
        ];

        let mut flags = 0u32;
        if self.inspection.show_clipping {
            flags |= 1;
        }
        if self.inspection.focus_peaking {
            flags |= 2;
        }
        if self.inspection.checkerboard_alpha {
            flags |= 4;
        }

        ShaderUniforms {
            uv_scale,
            uv_offset,
            tex_size: [img_w, img_h],
            exposure_ev: self.inspection.exposure_ev,
            flags,
            pad: [0.0; 4],
        }
    }
}

impl CallbackTrait for ViewportPaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(state) = callback_resources.get::<GpuViewportState>() else {
            return Vec::new();
        };
        state.ensure_or_enqueue(device, queue, &self.key, &self.rgba);
        let uniforms = self.compute_uniforms();
        state.update_slot_uniforms(device, queue, self.slot_id, &uniforms);
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(state) = callback_resources.get::<GpuViewportState>() else {
            return;
        };

        let slots = state.slots.lock();
        let Some(slot) = slots.get(&self.slot_id) else {
            return;
        };
        let mut textures = state.textures.lock();
        let tex = if let Some(exact) = textures.get(&self.key) {
            exact
        } else {
            let fallback_key = textures
                .lru
                .iter()
                .filter(|(k, _)| k.path == self.key.path)
                .max_by_key(|(k, _)| k.width.max(k.height))
                .map(|(k, _)| k.clone());
            let Some(fk) = fallback_key else {
                return;
            };
            let Some(fb) = textures.get(&fk) else {
                return;
            };
            fb
        };

        let use_nearest = self.zoom >= 2.5;
        let tex_bg = if use_nearest {
            &tex.bind_group_nearest
        } else {
            &tex.bind_group_linear
        };

        if let Some((x0, x1)) = self.split_clip_x {
            let vp = _info.viewport_in_pixels();
            let clip = _info.clip_rect_in_pixels();
            let sx0 = (vp.left_px + (vp.width_px as f32 * x0).round() as i32).max(clip.left_px);
            let sx1 = (vp.left_px + (vp.width_px as f32 * x1).round() as i32)
                .min(clip.left_px + clip.width_px);
            let sw = (sx1 - sx0).max(0) as u32;
            let sy = clip.top_px.max(0) as u32;
            let sh = clip.height_px.max(0) as u32;
            if sw == 0 || sh == 0 {
                return;
            }
            render_pass.set_scissor_rect(sx0.max(0) as u32, sy, sw, sh);
        }

        render_pass.set_pipeline(&state.pipeline);
        render_pass.set_bind_group(0, &slot.bind_group, &[]);
        render_pass.set_bind_group(1, tex_bg, &[]);
        render_pass.draw(0..6, 0..1);
    }
}
