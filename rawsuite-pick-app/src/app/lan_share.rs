//! Local-network HTTP server providing a full interactive fullscreen screenshare
//! of RawSuite: Pick in a browser (e.g., iPad / tablet) while the desktop window
//! remains in windowed mode.
//!
//! Both RawSuite: Develop and RawSuite: Pick share port `7878`: each app runs a
//! loopback backend on `127.0.0.1:0`, registers itself in
//! `~/.rawsuite-lan-share/<app>.json`, and whichever app binds `0.0.0.0:7878`
//! acts as the unified tabbed Hub proxying requests for both apps.

use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui;
use eframe::egui_wgpu::{RenderState, Renderer as EguiRenderer, RendererOptions, ScreenDescriptor};
use eframe::wgpu;
use rawsuite_pick_gpu::gpu_canvas::GpuViewportState;
use serde::{Deserialize, Serialize};

pub const DEFAULT_LAN_PORT: u16 = 7878;
pub const DEFAULT_REMOTE_WIDTH: u32 = 1280;
pub const DEFAULT_REMOTE_HEIGHT: u32 = 800;

const APP_ID: &str = "pick";
const APP_ICON_PNG: &[u8] = include_bytes!("../../../resources/icons/rawsuite-pick-256.png");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanShareState {
    pub frame_seq: u64,
    pub width: u32,
    pub height: u32,
    pub has_image: bool,
}

impl Default for LanShareState {
    fn default() -> Self {
        Self {
            frame_seq: 0,
            width: DEFAULT_REMOTE_WIDTH,
            height: DEFAULT_REMOTE_HEIGHT,
            has_image: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegistryEntry {
    app: String,
    port: u16,
    pid: u32,
}

#[derive(Debug, Clone, Serialize)]
struct AppInfo {
    id: &'static str,
    name: &'static str,
    online: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LanInputEvent {
    Resize {
        width: f32,
        height: f32,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
        #[serde(default)]
        button: u8,
    },
    PointerUp {
        x: f32,
        y: f32,
        #[serde(default)]
        button: u8,
    },
    PointerGone,
    Wheel {
        dx: f32,
        dy: f32,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
    },
    Key {
        key: String,
        pressed: bool,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        meta: bool,
    },
    Text {
        text: String,
    },
}

pub fn convert_remote_events(
    events: &[LanInputEvent],
    current_modifiers: &mut egui::Modifiers,
) -> (Vec<egui::Event>, Option<[u32; 2]>) {
    let mut out = Vec::with_capacity(events.len());
    let mut resize = None;
    for ev in events {
        match ev {
            LanInputEvent::Resize { width, height } => {
                if width.is_finite() && height.is_finite() {
                    let w = width.round().clamp(360.0, 1920.0) as u32;
                    let h = height.round().clamp(240.0, 1200.0) as u32;
                    resize = Some([w, h]);
                }
            }
            LanInputEvent::PointerMove { x, y } => {
                if x.is_finite() && y.is_finite() {
                    out.push(egui::Event::PointerMoved(egui::pos2(*x, *y)));
                }
            }
            LanInputEvent::PointerDown { x, y, button } => {
                if x.is_finite() && y.is_finite() {
                    let pos = egui::pos2(*x, *y);
                    out.push(egui::Event::PointerMoved(pos));
                    out.push(egui::Event::PointerButton {
                        pos,
                        button: map_pointer_button(*button),
                        pressed: true,
                        modifiers: *current_modifiers,
                    });
                }
            }
            LanInputEvent::PointerUp { x, y, button } => {
                if x.is_finite() && y.is_finite() {
                    let pos = egui::pos2(*x, *y);
                    out.push(egui::Event::PointerMoved(pos));
                    out.push(egui::Event::PointerButton {
                        pos,
                        button: map_pointer_button(*button),
                        pressed: false,
                        modifiers: *current_modifiers,
                    });
                }
            }
            LanInputEvent::PointerGone => out.push(egui::Event::PointerGone),
            LanInputEvent::Wheel {
                dx,
                dy,
                ctrl,
                shift,
                alt,
            } => {
                let mods = egui::Modifiers {
                    alt: *alt,
                    ctrl: *ctrl,
                    shift: *shift,
                    mac_cmd: false,
                    command: *ctrl,
                };
                *current_modifiers = mods;
                out.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(*dx, *dy),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: mods,
                });
            }
            LanInputEvent::Key {
                key,
                pressed,
                ctrl,
                shift,
                alt,
                meta,
            } => {
                let mods = egui::Modifiers {
                    alt: *alt,
                    ctrl: *ctrl,
                    shift: *shift,
                    mac_cmd: *meta,
                    command: *ctrl || *meta,
                };
                *current_modifiers = mods;
                if let Some(egui_key) = map_web_key(key) {
                    out.push(egui::Event::Key {
                        key: egui_key,
                        physical_key: None,
                        pressed: *pressed,
                        repeat: false,
                        modifiers: mods,
                    });
                }
            }
            LanInputEvent::Text { text } => {
                if !text.is_empty() {
                    out.push(egui::Event::Text(text.clone()));
                }
            }
        }
    }
    (out, resize)
}

fn map_pointer_button(button: u8) -> egui::PointerButton {
    match button {
        1 => egui::PointerButton::Middle,
        2 => egui::PointerButton::Secondary,
        _ => egui::PointerButton::Primary,
    }
}

fn map_web_key(key: &str) -> Option<egui::Key> {
    use egui::Key;
    match key {
        "ArrowDown" => Some(Key::ArrowDown),
        "ArrowLeft" => Some(Key::ArrowLeft),
        "ArrowRight" => Some(Key::ArrowRight),
        "ArrowUp" => Some(Key::ArrowUp),
        "Escape" => Some(Key::Escape),
        "Tab" => Some(Key::Tab),
        "Backspace" => Some(Key::Backspace),
        "Enter" => Some(Key::Enter),
        " " | "Space" => Some(Key::Space),
        "Delete" => Some(Key::Delete),
        "Home" => Some(Key::Home),
        "End" => Some(Key::End),
        "PageUp" => Some(Key::PageUp),
        "PageDown" => Some(Key::PageDown),
        "\\" | "Backslash" => Some(Key::Backslash),
        "-" => Some(Key::Minus),
        "=" | "+" => Some(Key::Equals),
        "[" => Some(Key::OpenBracket),
        "]" => Some(Key::CloseBracket),
        "," => Some(Key::Comma),
        "." => Some(Key::Period),
        "/" => Some(Key::Slash),
        "F11" => Some(Key::F11),
        s if s.len() == 1 => match s.chars().next()?.to_ascii_uppercase() {
            '0' => Some(Key::Num0),
            '1' => Some(Key::Num1),
            '2' => Some(Key::Num2),
            '3' => Some(Key::Num3),
            '4' => Some(Key::Num4),
            '5' => Some(Key::Num5),
            '6' => Some(Key::Num6),
            '7' => Some(Key::Num7),
            '8' => Some(Key::Num8),
            '9' => Some(Key::Num9),
            'A' => Some(Key::A),
            'B' => Some(Key::B),
            'C' => Some(Key::C),
            'D' => Some(Key::D),
            'E' => Some(Key::E),
            'F' => Some(Key::F),
            'G' => Some(Key::G),
            'H' => Some(Key::H),
            'I' => Some(Key::I),
            'J' => Some(Key::J),
            'K' => Some(Key::K),
            'L' => Some(Key::L),
            'M' => Some(Key::M),
            'N' => Some(Key::N),
            'O' => Some(Key::O),
            'P' => Some(Key::P),
            'Q' => Some(Key::Q),
            'R' => Some(Key::R),
            'S' => Some(Key::S),
            'T' => Some(Key::T),
            'U' => Some(Key::U),
            'V' => Some(Key::V),
            'W' => Some(Key::W),
            'X' => Some(Key::X),
            'Y' => Some(Key::Y),
            'Z' => Some(Key::Z),
            _ => None,
        },
        _ => None,
    }
}

fn registry_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".rawsuite-lan-share")
}

fn registry_file(app_id: &str) -> PathBuf {
    registry_dir().join(format!("{app_id}.json"))
}

fn write_registry(app_id: &str, port: u16) {
    let dir = registry_dir();
    let _ = fs::create_dir_all(&dir);
    let entry = RegistryEntry {
        app: app_id.to_string(),
        port,
        pid: std::process::id(),
    };
    if let Ok(json) = serde_json::to_vec(&entry) {
        let dest = registry_file(app_id);
        let tmp = dir.join(format!("{app_id}.{}.tmp", std::process::id()));
        if fs::write(&tmp, &json).is_ok() {
            let _ = fs::rename(&tmp, &dest);
        }
    }
}

fn read_registry_port(app_id: &str) -> Option<u16> {
    let data = fs::read(registry_file(app_id)).ok()?;
    let entry: RegistryEntry = serde_json::from_slice(&data).ok()?;
    Some(entry.port)
}

fn remove_registry_if_self(app_id: &str) {
    let path = registry_file(app_id);
    if let Ok(data) = fs::read(&path)
        && let Ok(entry) = serde_json::from_slice::<RegistryEntry>(&data)
        && entry.pid == std::process::id()
    {
        let _ = fs::remove_file(path);
    }
}

fn is_port_alive(port: u16) -> bool {
    TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(250),
    )
    .is_ok()
}

#[derive(Default)]
struct SharedSnapshot {
    state: LanShareState,
    frame_jpeg: Option<Vec<u8>>,
}

struct FrameHub {
    inner: Mutex<SharedSnapshot>,
    cv: Condvar,
}

impl FrameHub {
    fn new() -> Self {
        Self {
            inner: Mutex::new(SharedSnapshot::default()),
            cv: Condvar::new(),
        }
    }

    fn publish(&self, jpeg: Vec<u8>, width: u32, height: u32) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.frame_jpeg = Some(jpeg);
            guard.state.width = width;
            guard.state.height = height;
            guard.state.frame_seq = guard.state.frame_seq.wrapping_add(1);
            guard.state.has_image = true;
            self.cv.notify_all();
        }
    }

    fn notify_all(&self) {
        self.cv.notify_all();
    }

    fn wait_next_frame(
        &self,
        last_seq: u64,
        stop: &AtomicBool,
        timeout: Duration,
    ) -> Option<(u64, Vec<u8>)> {
        let mut guard = self.inner.lock().ok()?;
        let deadline = std::time::Instant::now() + timeout;
        while !stop.load(Ordering::Acquire) {
            if guard.state.frame_seq != last_seq
                && let Some(jpeg) = guard.frame_jpeg.clone()
            {
                return Some((guard.state.frame_seq, jpeg));
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let (next_guard, _) = self.cv.wait_timeout(guard, deadline - now).ok()?;
            guard = next_guard;
        }
        None
    }
}

struct RawFrameJob {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

pub struct FrameEncoder {
    slot: Arc<(Mutex<Option<RawFrameJob>>, Condvar)>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FrameEncoder {
    fn start(hub: Arc<FrameHub>) -> Self {
        let slot: Arc<(Mutex<Option<RawFrameJob>>, Condvar)> =
            Arc::new((Mutex::new(None), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let bg_slot = Arc::clone(&slot);
        let bg_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("lan-share-pick-jpeg".into())
            .spawn(move || {
                while !bg_stop.load(Ordering::Acquire) {
                    let job = {
                        let (lock, cv) = &*bg_slot;
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        while guard.is_none() && !bg_stop.load(Ordering::Acquire) {
                            guard = match cv.wait_timeout(guard, Duration::from_millis(200)) {
                                Ok((g, _)) => g,
                                Err(_) => return,
                            };
                        }
                        guard.take()
                    };
                    if let Some(job) = job
                        && let Some(jpeg) =
                            encode_rgba_jpeg_bytes(job.width, job.height, &job.rgba, 72)
                    {
                        hub.publish(jpeg, job.width, job.height);
                    }
                }
            })
            .ok();
        Self { slot, stop, thread }
    }

    pub fn submit(&self, rgba: Vec<u8>, width: u32, height: u32) {
        let (lock, cv) = &*self.slot;
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(RawFrameJob {
                rgba,
                width,
                height,
            });
            cv.notify_one();
        }
    }
}

impl Drop for FrameEncoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.slot.1.notify_all();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub struct LanShareServer {
    hub_port: u16,
    local_ip: IpAddr,
    stop: Arc<AtomicBool>,
    shared: Arc<FrameHub>,
    encoder: FrameEncoder,
    event_rx: mpsc::Receiver<LanInputEvent>,
    pending_events: VecDeque<LanInputEvent>,
    threads: Vec<JoinHandle<()>>,
}

impl LanShareServer {
    pub fn start(preferred_port: u16) -> Result<Self, String> {
        let backend_listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("Failed to bind local backend: {e}"))?;
        let backend_port = backend_listener
            .local_addr()
            .map_err(|e| format!("Failed to read backend port: {e}"))?
            .port();
        backend_listener
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to configure backend listener: {e}"))?;

        let (hub_listener, hub_port) = if preferred_port == 0 {
            let l = TcpListener::bind(("0.0.0.0", 0))
                .map_err(|e| format!("Failed to bind hub: {e}"))?;
            let p = l.local_addr().map_err(|e| e.to_string())?.port();
            l.set_nonblocking(true).map_err(|e| e.to_string())?;
            (Some(l), p)
        } else {
            match TcpListener::bind(("0.0.0.0", preferred_port)) {
                Ok(l) => {
                    l.set_nonblocking(true).map_err(|e| e.to_string())?;
                    (Some(l), preferred_port)
                }
                Err(_) => (None, preferred_port),
            }
        };

        write_registry(APP_ID, backend_port);

        let local_ip = detect_local_ipv4();
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(FrameHub::new());
        let encoder = FrameEncoder::start(Arc::clone(&shared));
        let (event_tx, event_rx) = mpsc::channel();
        let mut threads = Vec::new();

        {
            let bg_stop = Arc::clone(&stop);
            let bg_shared = Arc::clone(&shared);
            let tx = event_tx.clone();
            let t = std::thread::Builder::new()
                .name("lan-share-pick-backend".into())
                .spawn(move || serve_loop(backend_listener, &bg_stop, &bg_shared, &tx, false))
                .map_err(|e| format!("Failed to spawn backend thread: {e}"))?;
            threads.push(t);
        }

        if let Some(hub_l) = hub_listener {
            let bg_stop = Arc::clone(&stop);
            let bg_shared = Arc::clone(&shared);
            let tx = event_tx;
            let t = std::thread::Builder::new()
                .name("lan-share-hub".into())
                .spawn(move || serve_loop(hub_l, &bg_stop, &bg_shared, &tx, true))
                .map_err(|e| format!("Failed to spawn hub thread: {e}"))?;
            threads.push(t);
        } else if preferred_port != 0 {
            let bg_stop = Arc::clone(&stop);
            let bg_shared = Arc::clone(&shared);
            let tx = event_tx;
            let t = std::thread::Builder::new()
                .name("lan-share-hub-watcher".into())
                .spawn(move || {
                    while !bg_stop.load(Ordering::Acquire) {
                        if let Ok(hub_l) = TcpListener::bind(("0.0.0.0", preferred_port))
                            && hub_l.set_nonblocking(true).is_ok()
                        {
                            serve_loop(hub_l, &bg_stop, &bg_shared, &tx, true);
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                })
                .map_err(|e| format!("Failed to spawn hub watcher thread: {e}"))?;
            threads.push(t);
        }

        Ok(Self {
            hub_port,
            local_ip,
            stop,
            shared,
            encoder,
            event_rx,
            pending_events: VecDeque::new(),
            threads,
        })
    }

    pub fn url(&self) -> String {
        format!("http://{}:{}/?app={APP_ID}", self.local_ip, self.hub_port)
    }

    #[cfg(test)]
    pub fn port(&self) -> u16 {
        self.hub_port
    }

    #[cfg(test)]
    pub fn publish_frame_jpeg(&self, jpeg: Vec<u8>, width: u32, height: u32) {
        self.shared.publish(jpeg, width, height);
    }

    pub fn submit_raw_frame(&self, rgba: Vec<u8>, width: u32, height: u32) {
        self.encoder.submit(rgba, width, height);
    }

    pub fn drain_events(&mut self) -> Vec<LanInputEvent> {
        while let Ok(ev) = self.event_rx.try_recv() {
            self.pending_events.push_back(ev);
        }
        split_event_frame(&mut self.pending_events)
    }
}

fn split_event_frame(pending: &mut VecDeque<LanInputEvent>) -> Vec<LanInputEvent> {
    let mut out = Vec::new();
    let mut saw_release = false;
    while let Some(front) = pending.front() {
        if saw_release && matches!(front, LanInputEvent::PointerDown { .. }) {
            break;
        }
        let ev = pending.pop_front().unwrap();
        if matches!(
            ev,
            LanInputEvent::PointerUp { .. } | LanInputEvent::PointerGone
        ) {
            saw_release = true;
        }
        out.push(ev);
    }
    out
}

impl Drop for LanShareServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.shared.notify_all();
        remove_registry_if_self(APP_ID);
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

fn serve_loop(
    listener: TcpListener,
    stop: &Arc<AtomicBool>,
    shared: &Arc<FrameHub>,
    event_tx: &mpsc::Sender<LanInputEvent>,
    is_hub: bool,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                // On Windows, accepted sockets inherit non-blocking mode from
                // the listener. Restore blocking mode before setting timeouts
                // so read_http_request, write_all, and proxy io::copy never
                // abort prematurely with WouldBlock.
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
                let s_stop = Arc::clone(stop);
                let s_shared = Arc::clone(shared);
                let s_tx = event_tx.clone();
                let _ = std::thread::Builder::new()
                    .name("lan-share-conn".into())
                    .spawn(move || {
                        handle_connection(stream, &s_stop, &s_shared, &s_tx, is_hub);
                    });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn detect_local_ipv4() -> IpAddr {
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0")
        && socket.connect("8.8.8.8:80").is_ok()
        && let Ok(addr) = socket.local_addr()
    {
        return addr.ip();
    }
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut data = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        data.extend_from_slice(&chunk[..n]);
        if header_end.is_none()
            && let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let header_str = String::from_utf8_lossy(&data[..pos]);
            for line in header_str.lines().skip(1) {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0).min(1024 * 1024);
                }
            }
        }
        if let Some(end) = header_end
            && data.len() >= end + content_length
        {
            break;
        }
        if data.len() > 1024 * 1024 {
            return None;
        }
    }
    let end = header_end?;
    let header_str = String::from_utf8_lossy(&data[..end - 4]);
    let first_line = header_str.lines().next()?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let body_end = (end + content_length).min(data.len());
    Some((method, target, data[end..body_end].to_vec()))
}

fn handle_local_route(
    stream: &mut TcpStream,
    stop: &Arc<AtomicBool>,
    method: &str,
    target: &str,
    body: &[u8],
    shared: &Arc<FrameHub>,
    event_tx: &mpsc::Sender<LanInputEvent>,
) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("GET", "/icon.png") => {
            let _ = write_cached_response(
                stream,
                "200 OK",
                "image/png",
                "public, max-age=86400",
                APP_ICON_PNG,
            );
        }
        ("GET", "/api/state") => {
            let resp = shared
                .inner
                .lock()
                .ok()
                .and_then(|g| serde_json::to_vec(&g.state).ok())
                .unwrap_or_else(|| b"{}".to_vec());
            let _ = write_response(stream, "200 OK", "application/json", &resp);
        }
        ("GET", "/api/frame.jpg") => {
            let after_seq = query
                .split('&')
                .find_map(|p| p.strip_prefix("after="))
                .and_then(|v| v.parse::<u64>().ok());
            let result = if let Some(after) = after_seq {
                shared
                    .wait_next_frame(after, stop, Duration::from_secs(10))
                    .and_then(|(seq, jpeg)| {
                        let (w, h) = shared
                            .inner
                            .lock()
                            .ok()
                            .map(|g| (g.state.width, g.state.height))?;
                        Some((seq, w, h, jpeg))
                    })
            } else {
                shared.inner.lock().ok().and_then(|g| {
                    g.frame_jpeg
                        .clone()
                        .map(|jpeg| (g.state.frame_seq, g.state.width, g.state.height, jpeg))
                })
            };
            if let Some((seq, w, h, jpeg)) = result {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nX-Frame-Seq: {seq}\r\nX-Remote-Width: {w}\r\nX-Remote-Height: {h}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                    jpeg.len()
                );
                let _ = stream
                    .write_all(header.as_bytes())
                    .and_then(|()| stream.write_all(&jpeg))
                    .and_then(|()| stream.flush());
            } else {
                let _ = write_response(stream, "204 No Content", "text/plain", b"");
            }
        }
        ("GET", "/api/stream") => {
            let header = "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
            if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
                return;
            }
            let mut last_seq = u64::MAX;
            while !stop.load(Ordering::Acquire) {
                let Some((seq, jpeg)) =
                    shared.wait_next_frame(last_seq, stop, Duration::from_secs(1))
                else {
                    continue;
                };
                last_seq = seq;
                let part = format!(
                    "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                    jpeg.len()
                );
                if stream.write_all(part.as_bytes()).is_err()
                    || stream.write_all(&jpeg).is_err()
                    || stream.write_all(b"\r\n").is_err()
                    || stream.flush().is_err()
                {
                    break;
                }
            }
        }
        ("POST", "/api/events") => {
            if let Ok(events) = serde_json::from_slice::<Vec<LanInputEvent>>(body) {
                for ev in events {
                    let _ = event_tx.send(ev);
                }
                let _ = write_response(stream, "200 OK", "application/json", br#"{"ok":true}"#);
            } else {
                let _ = write_response(
                    stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"error":"invalid events json"}"#,
                );
            }
        }
        _ => {
            let _ = write_response(stream, "404 Not Found", "text/plain", b"Not Found");
        }
    }
}

fn proxy_to_peer(
    client: &mut TcpStream,
    peer_app: &str,
    method: &str,
    sub_target: &str,
    body: &[u8],
) {
    let Some(port) = read_registry_port(peer_app) else {
        let _ = write_response(
            client,
            "503 Service Unavailable",
            "application/json",
            br#"{"ok":false,"error":"app offline"}"#,
        );
        return;
    };
    let Ok(mut upstream) = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(500),
    ) else {
        let _ = write_response(
            client,
            "503 Service Unavailable",
            "application/json",
            br#"{"ok":false,"error":"app unreachable"}"#,
        );
        return;
    };
    let _ = upstream.set_nodelay(true);
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(
        if sub_target.starts_with("/api/stream") || sub_target.starts_with("/api/frame.jpg") {
            12
        } else {
            3
        },
    )));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(2)));
    let content_type_hdr = if body.is_empty() {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    let header = format!(
        "{method} {sub_target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{content_type_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if upstream.write_all(header.as_bytes()).is_err() || upstream.write_all(body).is_err() {
        let _ = write_response(client, "502 Bad Gateway", "text/plain", b"Bad Gateway");
        return;
    }
    let _ = std::io::copy(&mut upstream, client);
    let _ = client.flush();
}

fn handle_connection(
    mut stream: TcpStream,
    stop: &Arc<AtomicBool>,
    shared: &Arc<FrameHub>,
    event_tx: &mpsc::Sender<LanInputEvent>,
    is_hub: bool,
) {
    let Some((method, target, body)) = read_http_request(&mut stream) else {
        return;
    };
    let path = target.split('?').next().unwrap_or(&target);

    if !is_hub {
        handle_local_route(&mut stream, stop, &method, &target, &body, shared, event_tx);
        return;
    }

    match (method.as_str(), path) {
        ("GET", "/") | ("GET", "/index.html") => {
            let _ = write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                HUB_HTML.as_bytes(),
            );
        }
        ("GET", "/manifest.json") => {
            let _ = write_response(
                &mut stream,
                "200 OK",
                "application/manifest+json",
                MANIFEST_JSON.as_bytes(),
            );
        }
        ("GET", "/icon.png") => {
            let _ = write_cached_response(
                &mut stream,
                "200 OK",
                "image/png",
                "public, max-age=86400",
                APP_ICON_PNG,
            );
        }
        ("GET", "/api/apps") => {
            let apps = vec![
                AppInfo {
                    id: "pick",
                    name: "Pick",
                    online: true,
                },
                AppInfo {
                    id: "develop",
                    name: "Develop",
                    online: read_registry_port("develop").is_some_and(is_port_alive),
                },
            ];
            let json = serde_json::to_vec(&apps).unwrap_or_else(|_| b"[]".to_vec());
            let _ = write_response(&mut stream, "200 OK", "application/json", &json);
        }
        _ if path.starts_with("/pick/") => {
            let sub_target = target.strip_prefix("/pick").unwrap_or("/");
            handle_local_route(&mut stream, stop, &method, sub_target, &body, shared, event_tx);
        }
        _ if path.starts_with("/develop/") => {
            let sub_target = target.strip_prefix("/develop").unwrap_or("/");
            proxy_to_peer(&mut stream, "develop", &method, sub_target, &body);
        }
        _ => {
            handle_local_route(&mut stream, stop, &method, &target, &body, shared, event_tx);
        }
    }
}

fn write_cached_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache_control: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache_control}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write_cached_response(stream, status, content_type, "no-store", body)
}

const MANIFEST_JSON: &str = r##"{
  "name": "RawSuite",
  "short_name": "RawSuite",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#141416",
  "theme_color": "#141416",
  "icons": [
    {
      "src": "/icon.png?v=2",
      "sizes": "256x256",
      "type": "image/png"
    }
  ]
}"##;

const HUB_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no,viewport-fit=cover">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<meta name="apple-mobile-web-app-title" content="RawSuite">
<meta name="theme-color" content="#141416">
<link id="favicon" rel="icon" type="image/png" sizes="256x256" href="/icon.png?v=2">
<link rel="shortcut icon" type="image/png" href="/icon.png?v=2">
<link id="apple-icon" rel="apple-touch-icon" sizes="256x256" href="/icon.png?v=2">
<link rel="apple-touch-icon-precomposed" sizes="256x256" href="/icon.png?v=2">
<link rel="manifest" href="/manifest.json?v=2">
<title>RawSuite — Fullscreen Share</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; -webkit-tap-highlight-color: transparent; }
  html, body {
    margin: 0; padding: 0; width: 100%; height: 100%;
    background: #141416; color: #e2e8f0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    overflow: hidden; user-select: none; -webkit-user-select: none;
    touch-action: none;
  }
  #screen {
    position: fixed; inset: 0; width: 100%; height: 100%;
    object-fit: contain; pointer-events: none; display: block;
    background: #141416; z-index: 1;
  }
  #input-layer {
    position: fixed; inset: 0; width: 100%; height: 100%;
    touch-action: none; -webkit-touch-callout: none;
    -webkit-user-select: none; user-select: none;
    background: transparent; z-index: 5; cursor: default;
  }
  #status {
    position: fixed; inset: 0; display: flex; flex-direction: column;
    align-items: center; justify-content: center; gap: 14px;
    color: #cbd5e1; font-size: 15px; pointer-events: none; z-index: 10;
  }
  #status img { width: 72px; height: 72px; border-radius: 16px; }
  #tabs {
    position: fixed; top: calc(env(safe-area-inset-top, 6px) + 6px);
    left: 50%; transform: translateX(-50%);
    display: flex; gap: 4px; padding: 4px;
    border-radius: 999px;
    background: rgba(15, 23, 42, 0.72);
    border: 1px solid rgba(148, 163, 184, 0.28);
    backdrop-filter: blur(12px); -webkit-backdrop-filter: blur(12px);
    z-index: 20;
  }
  .tab {
    display: flex; align-items: center; gap: 6px;
    height: 30px; padding: 0 12px; border-radius: 999px;
    border: none; background: transparent; color: #cbd5e1;
    font-size: 13px; font-weight: 600; cursor: pointer;
  }
  .tab img { width: 18px; height: 18px; border-radius: 4px; }
  .tab.active { background: rgba(59, 130, 246, 0.85); color: #fff; }
  .tab.offline { opacity: 0.4; }
  #kbd-btn {
    position: fixed; right: 12px; bottom: calc(env(safe-area-inset-bottom, 8px) + 8px);
    width: 40px; height: 40px; border-radius: 999px;
    border: 1px solid rgba(148,163,184,0.35);
    background: rgba(15,23,42,0.55); color: #f8fafc;
    font-size: 18px; line-height: 1; display: flex; align-items: center; justify-content: center;
    backdrop-filter: blur(8px); -webkit-backdrop-filter: blur(8px);
    z-index: 20; cursor: pointer;
  }
  #kbd-input {
    position: fixed; left: -9999px; top: 0; width: 1px; height: 1px; opacity: 0;
  }
  #toast {
    position: fixed; top: calc(env(safe-area-inset-top, 6px) + 52px);
    left: 50%; transform: translateX(-50%) translateY(-6px);
    padding: 8px 14px; border-radius: 999px;
    background: rgba(127, 29, 29, 0.9);
    border: 1px solid rgba(248, 113, 113, 0.45);
    color: #fef2f2; font-size: 13px; font-weight: 500;
    backdrop-filter: blur(10px); -webkit-backdrop-filter: blur(10px);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
    pointer-events: none; z-index: 30;
    opacity: 0; transition: opacity 0.18s ease, transform 0.18s ease;
    max-width: calc(100vw - 24px); text-align: center;
  }
  #toast.show { opacity: 1; transform: translateX(-50%) translateY(0); }
  .hidden { display: none !important; }
</style>
</head>
<body>
  <div id="tabs">
    <button class="tab" data-app="pick" id="tab-pick">
      <img src="/pick/icon.png?v=2" onerror="this.style.display='none'" alt="">
      <span>Pick</span>
    </button>
    <button class="tab" data-app="develop" id="tab-develop">
      <img src="/develop/icon.png?v=2" onerror="this.style.display='none'" alt="">
      <span>Develop</span>
    </button>
  </div>
  <canvas id="screen"></canvas>
  <div id="input-layer"></div>
  <div id="status">
    <img id="status-logo" src="/icon.png?v=2" alt="RawSuite">
    <span id="status-text">Connecting to RawSuite...</span>
  </div>
  <div id="toast" role="alert" aria-live="polite"></div>
  <button id="kbd-btn" title="Toggle Keyboard" aria-label="Toggle Keyboard">&#9000;</button>
  <input id="kbd-input" type="text" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false">
<script>
const screen = document.getElementById('screen');
const sctx = screen.getContext('2d');
const inputLayer = document.getElementById('input-layer');
const statusEl = document.getElementById('status');
const statusLogo = document.getElementById('status-logo');
const statusText = document.getElementById('status-text');
const kbdBtn = document.getElementById('kbd-btn');
const kbdInput = document.getElementById('kbd-input');
const tabDevelop = document.getElementById('tab-develop');
const tabPick = document.getElementById('tab-pick');
const toastEl = document.getElementById('toast');
const favicon = document.getElementById('favicon');
const appleIcon = document.getElementById('apple-icon');

let toastTimer = null;
function showToast(msg) {
  toastEl.textContent = msg;
  toastEl.classList.add('show');
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastEl.classList.remove('show'), 3200);
}

let appsOnline = { pick: false, develop: false };
let appsKnown = false;

const params = new URLSearchParams(window.location.search);
let currentApp = params.get('app') === 'develop' ? 'develop' : 'pick';
let remoteW = 1280;
let remoteH = 800;
let lastSeq = -1;
let streamToken = 0;
let streamAbort = null;
let flushToken = 0;
let flushAbort = null;
let queue = [];
let flushing = false;
let activeTouches = new Map();
let lastPinchDist = null;
let primaryButtonDown = false;
let touchHandled = false;

function apiBase() { return '/' + currentApp; }

function sendPointerGoneTo(app) {
  fetch('/' + app + '/api/events', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify([{ type: 'pointer_gone' }])
  }).catch(() => {});
}

function resetInputState() {
  activeTouches.clear();
  lastPinchDist = null;
  if (primaryButtonDown) {
    primaryButtonDown = false;
    enqueue({ type: 'pointer_gone' });
  }
}

async function drawBlobToCanvas(blob, w, h) {
  if (w > 0 && h > 0) {
    remoteW = w;
    remoteH = h;
  }
  if (screen.width !== remoteW || screen.height !== remoteH) {
    screen.width = remoteW;
    screen.height = remoteH;
  }
  if (typeof createImageBitmap === 'function') {
    const bmp = await createImageBitmap(blob);
    sctx.drawImage(bmp, 0, 0, screen.width, screen.height);
    if (bmp.close) bmp.close();
  } else {
    const url = URL.createObjectURL(blob);
    await new Promise((resolve) => {
      const img = new Image();
      img.onload = () => {
        sctx.drawImage(img, 0, 0, screen.width, screen.height);
        URL.revokeObjectURL(url);
        resolve();
      };
      img.onerror = () => {
        URL.revokeObjectURL(url);
        resolve();
      };
      img.src = url;
    });
  }
  statusEl.classList.add('hidden');
}

async function frameLoop(token, app) {
  const base = '/' + app;
  let after = '';
  while (token === streamToken) {
    try {
      streamAbort = new AbortController();
      const res = await fetch(base + '/api/frame.jpg' + after, {
        cache: 'no-store',
        signal: streamAbort.signal
      });
      if (token !== streamToken) break;
      if (res.status === 200) {
        const seq = res.headers.get('X-Frame-Seq');
        const rw = parseInt(res.headers.get('X-Remote-Width') || '0', 10);
        const rh = parseInt(res.headers.get('X-Remote-Height') || '0', 10);
        const blob = await res.blob();
        if (token !== streamToken) break;
        await drawBlobToCanvas(blob, rw, rh);
        if (seq !== null) {
          lastSeq = seq;
          after = '?after=' + encodeURIComponent(seq);
        }
      } else if (res.status === 204) {
        await new Promise((r) => setTimeout(r, 100));
        continue;
      } else {
        await new Promise((r) => setTimeout(r, 250));
      }
    } catch (_) {
      if (token !== streamToken) break;
      await new Promise((r) => setTimeout(r, 250));
    }
  }
}

function selectApp(app) {
  const prevApp = currentApp;
  activeTouches.clear();
  lastPinchDist = null;
  primaryButtonDown = false;
  if (prevApp && prevApp !== app) {
    sendPointerGoneTo(prevApp);
  }
  flushToken += 1;
  if (flushAbort) {
    try { flushAbort.abort(); } catch (_) {}
    flushAbort = null;
  }
  flushing = false;
  flushScheduled = false;
  currentApp = app;
  queue = [];
  lastSeq = -1;
  streamToken += 1;
  if (streamAbort) {
    try { streamAbort.abort(); } catch (_) {}
    streamAbort = null;
  }
  tabDevelop.classList.toggle('active', app === 'develop');
  tabPick.classList.toggle('active', app === 'pick');
  const name = app === 'pick' ? 'RawSuite: Pick' : 'RawSuite: Develop';
  document.title = name + ' — Fullscreen Share';
  const iconUrl = '/' + app + '/icon.png?v=2';
  favicon.href = iconUrl;
  appleIcon.href = iconUrl;
  statusLogo.src = iconUrl;
  statusText.textContent = 'Connecting to ' + name + '...';
  statusEl.classList.remove('hidden');
  sendResize();
  frameLoop(streamToken, app);
}

async function switchOrWarn(app) {
  const name = app === 'pick' ? 'RawSuite: Pick' : 'RawSuite: Develop';
  if (appsKnown && !appsOnline[app]) {
    try {
      const res = await fetch('/api/apps', { cache: 'no-store' });
      if (res.ok) {
        const apps = await res.json();
        appsOnline = Object.fromEntries(apps.map(a => [a.id, !!a.online]));
        tabDevelop.classList.toggle('offline', !appsOnline.develop);
        tabPick.classList.toggle('offline', !appsOnline.pick);
      }
    } catch (_) {}
    if (!appsOnline[app]) {
      showToast(name + ' is not currently shared. Start Local Share in ' + name + ' to switch.');
      return;
    }
  }
  selectApp(app);
}

tabDevelop.addEventListener('click', (e) => { e.stopPropagation(); switchOrWarn('develop'); });
tabPick.addEventListener('click', (e) => { e.stopPropagation(); switchOrWarn('pick'); });

let flushScheduled = false;
function enqueue(ev) {
  if (ev.type === 'pointer_move' && queue.length > 0 && queue[queue.length - 1].type === 'pointer_move') {
    queue[queue.length - 1] = ev;
  } else {
    queue.push(ev);
  }
  const urgent = ev.type === 'pointer_down' || ev.type === 'pointer_up' || ev.type === 'pointer_gone';
  if (urgent) {
    if (!flushing) flushQueue();
  } else if (!flushScheduled) {
    flushScheduled = true;
    setTimeout(() => {
      flushScheduled = false;
      if (!flushing) flushQueue();
    }, 8);
  }
}

async function flushQueue() {
  if (flushing || queue.length === 0) return;
  flushing = true;
  const token = flushToken;
  const base = apiBase();
  while (token === flushToken && queue.length > 0) {
    const batch = queue.splice(0, 64);
    try {
      flushAbort = new AbortController();
      await fetch(base + '/api/events', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(batch),
        signal: flushAbort.signal
      });
    } catch (_) {
      break;
    }
  }
  if (token === flushToken) {
    flushAbort = null;
    flushing = false;
    if (queue.length > 0) flushQueue();
  }
}

function sendResize() {
  const w = Math.max(360, Math.min(1920, Math.round(window.innerWidth)));
  const h = Math.max(240, Math.min(1200, Math.round(window.innerHeight)));
  remoteW = w;
  remoteH = h;
  enqueue({ type: 'resize', width: w, height: h });
}

function syncRemoteSize() {}

function mapCoords(clientX, clientY) {
  syncRemoteSize();
  const rect = inputLayer.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return [0, 0];
  const imgAspect = remoteW / Math.max(1, remoteH);
  const boxAspect = rect.width / rect.height;
  let drawW = rect.width, drawH = rect.height, offX = 0, offY = 0;
  if (imgAspect > boxAspect) {
    drawH = rect.width / imgAspect;
    offY = (rect.height - drawH) * 0.5;
  } else {
    drawW = rect.height * imgAspect;
    offX = (rect.width - drawW) * 0.5;
  }
  const rx = ((clientX - rect.left - offX) / Math.max(1, drawW)) * remoteW;
  const ry = ((clientY - rect.top - offY) / Math.max(1, drawH)) * remoteH;
  return [Math.max(0, Math.min(remoteW, rx)), Math.max(0, Math.min(remoteH, ry))];
}

inputLayer.addEventListener('contextmenu', (e) => e.preventDefault());

function syncActiveTouches(touchList) {
  activeTouches.clear();
  for (const t of touchList) {
    activeTouches.set(t.identifier, [t.clientX, t.clientY]);
  }
}

inputLayer.addEventListener('touchstart', (e) => {
  e.preventDefault();
  touchHandled = true;
  syncActiveTouches(e.touches);
  if (e.touches.length === 2) {
    const t0 = e.touches[0], t1 = e.touches[1];
    lastPinchDist = Math.hypot(t0.clientX - t1.clientX, t0.clientY - t1.clientY);
    if (primaryButtonDown) {
      primaryButtonDown = false;
      enqueue({ type: 'pointer_gone' });
    }
    return;
  }
  if (e.touches.length === 1) {
    const t = e.touches[0];
    const [x, y] = mapCoords(t.clientX, t.clientY);
    primaryButtonDown = true;
    enqueue({ type: 'pointer_down', x, y, button: 0 });
  }
}, { passive: false });

inputLayer.addEventListener('touchmove', (e) => {
  e.preventDefault();
  syncActiveTouches(e.touches);
  if (e.touches.length === 2) {
    const t0 = e.touches[0], t1 = e.touches[1];
    const dist = Math.hypot(t0.clientX - t1.clientX, t0.clientY - t1.clientY);
    if (lastPinchDist !== null) {
      const delta = (dist - lastPinchDist) * 1.5;
      if (Math.abs(delta) > 0.5) {
        enqueue({ type: 'wheel', dx: 0, dy: delta, ctrl: false, shift: false, alt: false });
      }
    }
    lastPinchDist = dist;
    return;
  }
  if (e.touches.length === 1) {
    const t = e.touches[0];
    const [x, y] = mapCoords(t.clientX, t.clientY);
    enqueue({ type: 'pointer_move', x, y });
  }
}, { passive: false });

function endTouch(e) {
  e.preventDefault();
  syncActiveTouches(e.touches);
  if (e.touches.length < 2) lastPinchDist = null;
  if (e.touches.length === 0 && primaryButtonDown) {
    const t = e.changedTouches[0];
    primaryButtonDown = false;
    if (t) {
      const [x, y] = mapCoords(t.clientX, t.clientY);
      enqueue({ type: 'pointer_up', x, y, button: 0 });
    }
    enqueue({ type: 'pointer_gone' });
  }
}

inputLayer.addEventListener('touchend', endTouch, { passive: false });
inputLayer.addEventListener('touchcancel', endTouch, { passive: false });

inputLayer.addEventListener('mousedown', (e) => {
  if (touchHandled) return;
  e.preventDefault();
  const [x, y] = mapCoords(e.clientX, e.clientY);
  if (e.button === 0) primaryButtonDown = true;
  enqueue({ type: 'pointer_down', x, y, button: e.button || 0 });
});

window.addEventListener('mousemove', (e) => {
  if (touchHandled) return;
  if (primaryButtonDown && (e.buttons & 1) === 0) {
    primaryButtonDown = false;
    const [x, y] = mapCoords(e.clientX, e.clientY);
    enqueue({ type: 'pointer_up', x, y, button: 0 });
    return;
  }
  const [x, y] = mapCoords(e.clientX, e.clientY);
  enqueue({ type: 'pointer_move', x, y });
});

window.addEventListener('mouseup', (e) => {
  if (touchHandled) return;
  const [x, y] = mapCoords(e.clientX, e.clientY);
  if (e.button === 0) primaryButtonDown = false;
  enqueue({ type: 'pointer_up', x, y, button: e.button || 0 });
});

inputLayer.addEventListener('mouseleave', () => {
  if (touchHandled || primaryButtonDown) return;
  enqueue({ type: 'pointer_gone' });
});

inputLayer.addEventListener('wheel', (e) => {
  e.preventDefault();
  enqueue({
    type: 'wheel',
    dx: -e.deltaX,
    dy: -e.deltaY,
    ctrl: !!e.ctrlKey || !!e.metaKey,
    shift: !!e.shiftKey,
    alt: !!e.altKey
  });
}, { passive: false });

window.addEventListener('blur', resetInputState);
document.addEventListener('visibilitychange', () => {
  if (document.hidden) resetInputState();
});

function forwardKey(e, pressed) {
  if (e.target === kbdInput && !e.ctrlKey && !e.metaKey && e.key.length === 1) return;
  enqueue({
    type: 'key',
    key: e.key,
    pressed,
    ctrl: !!e.ctrlKey,
    shift: !!e.shiftKey,
    alt: !!e.altKey,
    meta: !!e.metaKey
  });
}

window.addEventListener('keydown', (e) => forwardKey(e, true));
window.addEventListener('keyup', (e) => forwardKey(e, false));

kbdBtn.addEventListener('click', (e) => { e.stopPropagation(); kbdInput.focus(); });
kbdInput.addEventListener('input', () => {
  if (kbdInput.value) {
    enqueue({ type: 'text', text: kbdInput.value });
    kbdInput.value = '';
  }
});
window.addEventListener('resize', () => sendResize());

let offlineStreak = 0;
async function pollApps() {
  try {
    const res = await fetch('/api/apps', { cache: 'no-store' });
    if (res.ok) {
      const apps = await res.json();
      const map = Object.fromEntries(apps.map(a => [a.id, !!a.online]));
      appsOnline = map;
      appsKnown = true;
      tabDevelop.classList.toggle('offline', !map.develop);
      tabPick.classList.toggle('offline', !map.pick);
      if (map[currentApp]) {
        offlineStreak = 0;
      } else {
        offlineStreak += 1;
        if (offlineStreak >= 3) {
          const alt = apps.find(a => a.online);
          if (alt) {
            offlineStreak = 0;
            selectApp(alt.id);
          }
        }
      }
    }
  } catch (_) {}
  setTimeout(pollApps, 2000);
}

selectApp(currentApp);
pollApps();
</script>
</body>
</html>
"##;

pub struct LanShareRenderer {
    pub ctx: egui::Context,
    pub renderer: EguiRenderer,
    pub width: u32,
    pub height: u32,
    pub target_tex: wgpu::Texture,
    pub target_view: wgpu::TextureView,
    staging_buf: wgpu::Buffer,
    padded_bytes_per_row: u32,
    pub icons: super::icons::Icons,
    pub splash_logo: Option<egui::TextureHandle>,
    pub modifiers: egui::Modifiers,
    pub last_rendered_at: std::time::Instant,
}

impl LanShareRenderer {
    pub fn new(render_state: &RenderState, width: u32, height: u32) -> Self {
        let width = width.clamp(360, 1920);
        let height = height.clamp(240, 1200);
        let ctx = egui::Context::default();
        super::apply_darkroom_theme(&ctx);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        let icons = super::icons::Icons::load(&ctx);
        let splash_logo = super::load_rgba_texture(&ctx, "rawsuite_pick_logo_remote", super::APP_ICON_512);
        let mut renderer = EguiRenderer::new(
            &render_state.device,
            wgpu::TextureFormat::Rgba8Unorm,
            RendererOptions::default(),
        );
        GpuViewportState::init_into_renderer(
            &mut renderer,
            render_state,
            wgpu::TextureFormat::Rgba8Unorm,
            ctx.clone(),
        );
        let (target_tex, target_view, staging_buf, padded_bytes_per_row) =
            create_target_and_staging(&render_state.device, width, height);
        Self {
            ctx,
            renderer,
            width,
            height,
            target_tex,
            target_view,
            staging_buf,
            padded_bytes_per_row,
            icons,
            splash_logo,
            modifiers: egui::Modifiers::NONE,
            last_rendered_at: std::time::Instant::now() - Duration::from_secs(10),
        }
    }

    pub fn resize_if_needed(&mut self, device: &wgpu::Device, width: u32, height: u32) -> bool {
        let width = width.clamp(360, 1920);
        let height = height.clamp(240, 1200);
        if self.width == width && self.height == height {
            return false;
        }
        let (tex, view, staging, padded) = create_target_and_staging(device, width, height);
        self.target_tex = tex;
        self.target_view = view;
        self.staging_buf = staging;
        self.padded_bytes_per_row = padded;
        self.width = width;
        self.height = height;
        true
    }

    pub fn render_and_submit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        full_output: egui::FullOutput,
        server: &LanShareServer,
    ) {
        let textures_delta = full_output.textures_delta;
        let clipped_primitives = self.ctx.tessellate(full_output.shapes, 1.0);
        let screen_descriptor = ScreenDescriptor {
            size_in_pixels: [self.width, self.height],
            pixels_per_point: 1.0,
        };
        for (id, image_deltas) in &textures_delta.set {
            for image_delta in image_deltas {
                self.renderer
                    .update_texture(device, queue, *id, image_delta);
            }
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rawsuite_pick_lan_share_egui_encoder"),
        });
        let user_cmds = self.renderer.update_buffers(
            device,
            queue,
            &mut encoder,
            &clipped_primitives,
            &screen_descriptor,
        );
        {
            let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rawsuite_pick_lan_share_egui_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.04,
                            g: 0.05,
                            b: 0.08,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            let mut rpass = rpass.forget_lifetime();
            self.renderer
                .render(&mut rpass, &clipped_primitives, &screen_descriptor);
        }
        encoder.copy_texture_to_buffer(
            self.target_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.staging_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(user_cmds.into_iter().chain(std::iter::once(encoder.finish())));
        for id in &textures_delta.free {
            self.renderer.free_texture(id);
        }

        let slice = self.staging_buf.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        if let Ok(Ok(())) = rx.recv()
            && let Ok(mapped) = slice.get_mapped_range()
        {
            let unpadded = (self.width * 4) as usize;
            let padded = self.padded_bytes_per_row as usize;
            let mut rgba = Vec::with_capacity(unpadded * self.height as usize);
            for row in 0..self.height as usize {
                let start = row * padded;
                rgba.extend_from_slice(&mapped[start..start + unpadded]);
            }
            drop(mapped);
            self.staging_buf.unmap();
            server.submit_raw_frame(rgba, self.width, self.height);
        } else {
            self.staging_buf.unmap();
        }
    }
}

fn create_target_and_staging(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Buffer, u32) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rawsuite_pick_lan_share_target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let unpadded = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rawsuite_pick_lan_share_staging"),
        size: padded as u64 * height as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    (tex, view, staging, padded)
}

fn encode_rgba_jpeg_bytes(width: u32, height: u32, rgba: &[u8], quality: u8) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder.encode_image(&rgb).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_remote_events_maps_pointer_resize_and_keys() {
        let mut mods = egui::Modifiers::NONE;
        let input = vec![
            LanInputEvent::Resize {
                width: 1194.0,
                height: 834.0,
            },
            LanInputEvent::PointerDown {
                x: 50.0,
                y: 80.0,
                button: 0,
            },
            LanInputEvent::Key {
                key: "p".to_string(),
                pressed: true,
                ctrl: false,
                shift: false,
                alt: false,
                meta: false,
            },
        ];
        let (events, resize) = convert_remote_events(&input, &mut mods);
        assert_eq!(resize, Some([1194, 834]));
        assert!(matches!(events[0], egui::Event::PointerMoved(_)));
        assert!(matches!(
            events[1],
            egui::Event::PointerButton { pressed: true, .. }
        ));
        assert!(matches!(
            events[2],
            egui::Event::Key {
                key: egui::Key::P,
                pressed: true,
                ..
            }
        ));
    }

    #[test]
    fn server_serves_hub_icons_manifest_and_batched_events() {
        let mut server = LanShareServer::start(0).expect("start server");
        let port = server.port();
        server.publish_frame_jpeg(vec![0xFF, 0xD8, 0xFF, 0xD9], 1024, 768);

        let http_call = |req: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            s.write_all(req.as_bytes()).expect("write");
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).expect("read");
            String::from_utf8_lossy(&resp).into_owned()
        };

        let index = http_call("GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(index.starts_with("HTTP/1.1 200 OK"));
        assert!(index.contains("apple-touch-icon"));
        assert!(index.contains("/manifest.json"));
        assert!(index.contains("tab-develop"));
        assert!(index.contains("tab-pick"));

        let icon = http_call("GET /pick/icon.png HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(icon.starts_with("HTTP/1.1 200 OK"));
        assert!(icon.contains("Content-Type: image/png"));

        let state = http_call("GET /pick/api/state HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(state.contains("\"width\":1024"));
        assert!(state.contains("\"frame_seq\":1"));

        let body = r#"[{"type":"pointer_move","x":42.5,"y":10.0}]"#;
        let post = format!(
            "POST /pick/api/events HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let resp = http_call(&post);
        assert!(resp.contains("\"ok\":true"));
        assert_eq!(server.drain_events().len(), 1);
    }
}
