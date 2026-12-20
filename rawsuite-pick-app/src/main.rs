//! RawSuite: Pick executable entry point with OS single-instance forwarding.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clap::Parser;
use eframe::egui;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use parking_lot::Mutex;
use rawsuite_pick_app::app::RawSuitePickApp;
use rawsuite_pick_app::single_instance::{InstanceStart, acquire_or_forward};
use rawsuite_pick_io::persistence::{app_data_root, load_user_profile, user_profile_path};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(
    name = "rawsuite-pick",
    about = "RawSuite: Pick — Ultra-fast GPU-accelerated RAW & photo culling app"
)]
struct Cli {
    /// Optional folder path(s) to open immediately in tabs
    folders: Vec<PathBuf>,
    /// Skip startup splash screen
    #[arg(long)]
    no_splash: bool,
}

fn init_file_logger() {
    let base_dir = user_profile_path()
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(app_data_root);
    let dirs = rawsuite_pick_app::logging::LogDirs::ensure(&base_dir);
    let log_dir = dirs.logs_dir;
    let crashes_dir = dirs.crashes_dir;
    let log_path = log_dir.join("rawsuite-pick.log");
    if let Ok(meta) = std::fs::metadata(&log_path)
        && meta.len() > 5 * 1024 * 1024
    {
        let backup = log_dir.join("rawsuite-pick.log.1");
        let _ = std::fs::rename(&log_path, backup);
    }
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,wgpu=warn,naga=warn"));

    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
    }

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = rawsuite_pick_app::logging::write_crash_report(
            &crashes_dir,
            "RawSuite: Pick",
            env!("CARGO_PKG_VERSION"),
            info,
        );
        if let Some(path) = report {
            tracing::error!("PANIC (report: {}): {info}", path.display());
        } else {
            tracing::error!("PANIC: {info}");
        }
        prev_hook(info);
    }));
    tracing::info!(
        "RawSuite: Pick v{} started (log: {})",
        env!("CARGO_PKG_VERSION"),
        log_path.display()
    );
}

fn main() -> eframe::Result {
    init_file_logger();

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

    let icon_bytes = include_bytes!("../../resources/icons/rawsuite-pick-256.png");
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
            label: Some("rawsuite_pick_wgpu_device"),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d.min(16384),
                ..base_limits
            },
            ..Default::default()
        }
    });

    let profile = load_user_profile();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("RawSuite: Pick — High-Speed RAW & Photo Culler")
        .with_inner_size(profile.window_size)
        .with_min_inner_size([960.0, 640.0])
        .with_maximized(profile.maximized)
        .with_icon(Arc::new(icon_data));
    if !profile.maximized
        && let Some([x, y]) = profile.window_pos
    {
        viewport = viewport.with_position(egui::pos2(x, y));
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        centered: profile.window_pos.is_none(),
        wgpu_options: WgpuConfiguration {
            wgpu_setup: WgpuSetup::CreateNew(wgpu_setup),
            ..Default::default()
        },
        ..Default::default()
    };

    let folders = cli.folders;
    let skip_splash = cli.no_splash;
    eframe::run_native(
        "RawSuite: Pick",
        options,
        Box::new(move |cc| {
            *wakeup_ctx.lock() = Some(cc.egui_ctx.clone());
            Ok(Box::new(RawSuitePickApp::new(
                cc,
                folders,
                skip_splash,
                Some(ipc_rx),
                Some(instance_guard),
                profile,
            )))
        }),
    )
}
