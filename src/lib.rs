//! SmartCull core library: fast multicore RAW/image scanning, decoding,
//! GPU-ready inspection metrics, single-instance IPC, session persistence,
//! and Recycle-Bin-safe trash handling.

pub mod app;
pub mod batch_tools;
pub mod decoder;
pub mod focus_point;
pub mod gpu_canvas;
pub mod model;
pub mod persistence;
pub mod pipeline;
pub mod raw_preview;
pub mod scanner;
pub mod single_instance;
pub mod trash_ops;
