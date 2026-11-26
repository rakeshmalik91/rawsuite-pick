//! SmartCull executable entry point with OS single-instance forwarding.

use clap::Parser;
use eframe::egui;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use parking_lot::Mutex;
use smart_cull::app::SmartCullApp;
use smart_cull::persistence::app_data_root;
use smart_cull::single_instance::{acquire_or_forward, InstanceStart};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "smart-cull", about = "Ultra-fast GPU-accelerated RAW & photo culling app")]
struct Cli {
    /// Optional folder path(s) to open immediately in tabs
    folders: Vec<PathBuf>,
    /// Skip startup splash screen
    #[arg(long)]
    no_splash: bool,
}

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let wakeup_ctx: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));

    let instance_guard = match acquire_or_forward(
        &app_data_root(),
        &cli.folders,
        Some(Arc::clone(&wakeup_ctx)),
    ) {
        InstanceStart::Primary(guard) => guard,
        InstanceStart::ForwardedToExisting => {
            return Ok(());
        }
    };

    let ipc_rx = instance_guard.receiver();

    let icon_bytes = include_bytes!("../resources/icons/smart-cull-256.png");
    let icon_data = eframe::icon_data::from_png_bytes(icon_bytes).unwrap_or_default();

    let mut wgpu_setup = WgpuSetupCreateNew::without_display_handle();
    wgpu_setup.power_preference = wgpu::PowerPreference::HighPerformance;
    wgpu_setup.device_descriptor = Arc::new(|adapter| {
        let adapter_limits = adapter.limits();
        let base_limits = if adapter.get_info().backend == wgpu::Backend::Gl {
            wgpu::Limits::downlevel_webgl2_defaults()
        } else {
            wgpu::Limits::default()
        };
        wgpu::DeviceDescriptor {
            label: Some("smart_cull_wgpu_device"),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d.min(16384),
                ..base_limits
            },
            ..Default::default()
        }
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SmartCull — High-Speed RAW & Photo Culler")
            .with_inner_size([1440.0, 920.0])
            .with_min_inner_size([960.0, 640.0])
            .with_icon(Arc::new(icon_data)),
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        wgpu_options: WgpuConfiguration {
            wgpu_setup: WgpuSetup::CreateNew(wgpu_setup),
            ..Default::default()
        },
        ..Default::default()
    };

    let folders = cli.folders;
    let skip_splash = cli.no_splash;
    eframe::run_native(
        "SmartCull",
        options,
        Box::new(move |cc| {
            *wakeup_ctx.lock() = Some(cc.egui_ctx.clone());
            Ok(Box::new(SmartCullApp::new(
                cc,
                folders,
                skip_splash,
                Some(ipc_rx),
                Some(instance_guard),
            )))
        }),
    )
}
