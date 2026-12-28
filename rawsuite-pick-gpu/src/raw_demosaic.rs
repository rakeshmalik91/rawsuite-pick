//! Headless `wgpu` compute pipeline for fast 16-bit Bayer RAW demosaicing.

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;
use parking_lot::Mutex;
use std::sync::OnceLock;

/// Uniform parameters for [`GpuRawDemosaic`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RawDemosaicParams {
    pub raw_width: u32,
    pub raw_height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub out_width: u32,
    pub out_height: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    /// CFA color index (0=R, 1=G, 2=B) for `(0,0), (1,0), (0,1), (1,1)`.
    pub cfa: [u32; 4],
    pub black_level: [f32; 4],
    pub inv_range: [f32; 4],
    pub wb_coeffs: [f32; 4],
    pub ccm0: [f32; 4],
    pub ccm1: [f32; 4],
    pub ccm2: [f32; 4],
}

/// Reusable GPU compute context for Bayer demosaic -> packed RGBA8.
pub struct GpuRawDemosaic {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

static SHARED_DEMOSAIC: OnceLock<Option<Mutex<GpuRawDemosaic>>> = OnceLock::new();

impl GpuRawDemosaic {
    /// Returns a lazily initialized shared GPU demosaic context, or `None` if no
    /// suitable GPU adapter is available.
    pub fn shared() -> Option<&'static Mutex<GpuRawDemosaic>> {
        SHARED_DEMOSAIC
            .get_or_init(|| Self::new().map(Mutex::new))
            .as_ref()
    }

    pub fn new() -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = pollster_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;

        let (device, queue) = pollster_block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rawsuite-pick-raw-demosaic"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: adapter
                    .limits()
                    .max_storage_buffer_binding_size
                    .min(512 * 1024 * 1024),
                max_buffer_size: adapter.limits().max_buffer_size.min(512 * 1024 * 1024),
                ..wgpu::Limits::default()
            },
            ..Default::default()
        }))
        .ok()?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("raw_demosaic_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("shader_raw_demosaic.wgsl").into(),
            ),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("raw_demosaic_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("raw_demosaic_pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("raw_demosaic_pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        Some(Self {
            device,
            queue,
            pipeline,
            bind_group_layout,
        })
    }

    /// Demosaics a tightly-packed 16-bit Bayer buffer into `out_width × out_height` RGBA8 bytes.
    pub fn demosaic_u16(&self, raw_u16: &[u16], params: &RawDemosaicParams) -> Result<Vec<u8>, String> {
        let expected = (params.raw_width as usize)
            .checked_mul(params.raw_height as usize)
            .ok_or_else(|| "RAW dimensions overflow".to_string())?;
        if raw_u16.len() < expected {
            return Err("RAW buffer smaller than dimensions".to_string());
        }
        let raw_bytes: &[u8] = bytemuck::cast_slice(&raw_u16[..expected]);
        let pad_bytes = (4 - (raw_bytes.len() % 4)) % 4;
        let raw_buf_size = (raw_bytes.len() + pad_bytes) as u64;

        let out_pixels = (params.out_width as u64)
            .checked_mul(params.out_height as u64)
            .ok_or_else(|| "Output dimensions overflow".to_string())?;
        let out_size = out_pixels * 4;

        let params_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("raw_demosaic_params"),
            size: std::mem::size_of::<RawDemosaicParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&params_buf, 0, bytemuck::bytes_of(params));

        let raw_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("raw_demosaic_input"),
            size: raw_buf_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if pad_bytes == 0 {
            self.queue.write_buffer(&raw_buf, 0, raw_bytes);
        } else {
            let mut padded = Vec::with_capacity(raw_buf_size as usize);
            padded.extend_from_slice(raw_bytes);
            padded.resize(raw_buf_size as usize, 0);
            self.queue.write_buffer(&raw_buf, 0, &padded);
        }

        let out_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("raw_demosaic_output"),
            size: out_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("raw_demosaic_readback"),
            size: out_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("raw_demosaic_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: raw_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: out_buf.as_entire_binding(),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("raw_demosaic_enc"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("raw_demosaic_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            let gx = params.out_width.div_ceil(16);
            let gy = params.out_height.div_ceil(16);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(&out_buf, 0, &readback_buf, 0, out_size);
        self.queue.submit(Some(encoder.finish()));

        let slice = readback_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv()
            .map_err(|e| format!("GPU readback channel failed: {e}"))?
            .map_err(|e| format!("GPU map_async failed: {e:?}"))?;

        let data = slice
            .get_mapped_range()
            .map_err(|e| format!("GPU get_mapped_range failed: {e:?}"))?;
        let result = data.to_vec();
        drop(data);
        readback_buf.unmap();
        Ok(result)
    }
}

/// Minimal synchronous future executor for `wgpu`'s immediately-ready adapter/device futures.
fn pollster_block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    fn clone(p: *const ()) -> RawWaker {
        RawWaker::new(p, &VTABLE)
    }
    fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(future);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}
