//! Pure-`std` single-instance lock (`File::try_lock`) and localhost IPC forwarder.
//!
//! When a second instance of RawSuite: Pick is launched (with or without folder arguments),
//! it connects to the running primary instance over loopback TCP, forwards the requested
//! folder paths + focus command, and exits cleanly.

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcCommand {
    Focus,
    OpenFolders(Vec<PathBuf>),
}

/// Keeps the OS file lock and TCP IPC server alive for the primary application instance.
pub struct SingleInstanceGuard {
    _lock_file: File,
    port_path: PathBuf,
    rx: Receiver<IpcCommand>,
}

impl SingleInstanceGuard {
    pub fn receiver(&self) -> Receiver<IpcCommand> {
        self.rx.clone()
    }

    pub fn attach_egui_wakeup(&self, ctx: egui::Context) {
        // Wakeup is triggered inside the IPC listener once egui context is available.
        let _ = ctx;
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.port_path);
    }
}

pub enum InstanceStart {
    Primary(SingleInstanceGuard),
    ForwardedToExisting,
}

/// Acquires the single-instance lock or forwards `folders` to the already-running instance.
pub fn acquire_or_forward(
    app_data_dir: &Path,
    folders: &[PathBuf],
    wakeup_tx: Option<Arc<parking_lot::Mutex<Option<egui::Context>>>>,
) -> InstanceStart {
    let _ = fs::create_dir_all(app_data_dir);
    let lock_path = app_data_dir.join("instance.lock");
    let port_path = app_data_dir.join("ipc.port");

    let lock_file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(f) => f,
        Err(_) => {
            return start_primary_without_lock(port_path, wakeup_tx);
        }
    };

    match lock_file.try_lock() {
        Ok(()) => {
            let guard = start_primary(lock_file, port_path, wakeup_tx);
            InstanceStart::Primary(guard)
        }
        Err(_) => {
            // Secondary instance: forward requested folders (or focus) to existing instance.
            let abs_folders: Vec<PathBuf> = folders
                .iter()
                .map(|p| {
                    let resolved = p.canonicalize().unwrap_or_else(|_| p.clone());
                    clean_windows_verbatim_path(resolved)
                })
                .collect();
            let cmd = if abs_folders.is_empty() {
                IpcCommand::Focus
            } else {
                IpcCommand::OpenFolders(abs_folders)
            };
            let _ = forward_to_existing(&port_path, &cmd);
            InstanceStart::ForwardedToExisting
        }
    }
}

fn clean_windows_verbatim_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn start_primary_without_lock(
    port_path: PathBuf,
    wakeup_ctx: Option<Arc<parking_lot::Mutex<Option<egui::Context>>>>,
) -> InstanceStart {
    let dummy = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(port_path.with_extension("fallback.lock"))
        .expect("open fallback lock");
    InstanceStart::Primary(start_primary(dummy, port_path, wakeup_ctx))
}

fn start_primary(
    lock_file: File,
    port_path: PathBuf,
    wakeup_ctx: Option<Arc<parking_lot::Mutex<Option<egui::Context>>>>,
) -> SingleInstanceGuard {
    let (tx, rx) = unbounded::<IpcCommand>();

    if let Ok(listener) = TcpListener::bind("127.0.0.1:0") {
        if let Ok(addr) = listener.local_addr() {
            let _ = fs::write(&port_path, addr.to_string());
        }
        let _ = thread::Builder::new()
            .name("sc-ipc-server".to_string())
            .spawn(move || accept_loop(listener, tx, wakeup_ctx));
    }

    SingleInstanceGuard {
        _lock_file: lock_file,
        port_path,
        rx,
    }
}

fn accept_loop(
    listener: TcpListener,
    tx: Sender<IpcCommand>,
    wakeup_ctx: Option<Arc<parking_lot::Mutex<Option<egui::Context>>>>,
) {
    for stream in listener.incoming().flatten() {
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_ok()
            && let Ok(cmd) = serde_json::from_str::<IpcCommand>(line.trim()) {
                let _ = tx.send(cmd);
                let _ = (&stream).write_all(b"OK\n");
                let _ = (&stream).flush();
                if let Some(ctx_holder) = &wakeup_ctx
                    && let Some(ctx) = ctx_holder.lock().as_ref() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        ctx.request_repaint();
                    }
            }
    }
}

fn forward_to_existing(port_path: &Path, cmd: &IpcCommand) -> bool {
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        if let Ok(addr_str) = fs::read_to_string(port_path)
            && let Ok(addr) = addr_str.trim().parse::<SocketAddr>()
                && let Ok(mut stream) =
                    TcpStream::connect_timeout(&addr, Duration::from_millis(400))
                    && let Ok(json) = serde_json::to_string(cmd) {
                        let _ = stream.write_all(json.as_bytes());
                        let _ = stream.write_all(b"\n");
                        let _ = stream.flush();
                        let mut ack = String::new();
                        let _ = BufReader::new(stream).read_line(&mut ack);
                        return ack.trim() == "OK";
                    }
        thread::sleep(Duration::from_millis(50));
    }
    false
}
