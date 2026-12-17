use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use eframe::egui;
use parking_lot::Mutex;
use rawsuite_pick_core::model::{DecodeTier, DecodedFrame};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

enum Request {
    Play {
        generation: u64,
        path: PathBuf,
        max_edge: u32,
    },
    Stop,
    Shutdown,
}

pub(super) struct VideoFrame {
    pub generation: u64,
    pub frame: DecodedFrame,
}

pub(super) enum VideoStatus {
    Ready {
        generation: u64,
        duration: Option<f64>,
    },
    Failed {
        generation: u64,
        message: String,
    },
    Ended {
        generation: u64,
    },
}

pub(super) struct VideoPlayback {
    request_tx: Sender<Request>,
    frame_rx: Receiver<VideoFrame>,
    status_rx: Receiver<VideoStatus>,
    child: Arc<Mutex<Option<Child>>>,
    generation: Arc<AtomicU64>,
}

impl VideoPlayback {
    pub(super) fn new(ctx: egui::Context) -> Result<Self, std::io::Error> {
        let (request_tx, request_rx) = unbounded();
        let (frame_tx, frame_rx) = bounded(1);
        let (status_tx, status_rx) = unbounded();
        let child = Arc::new(Mutex::new(None));
        let generation = Arc::new(AtomicU64::new(0));
        let worker_child = Arc::clone(&child);
        let worker_generation = Arc::clone(&generation);

        std::thread::Builder::new()
            .name("rawsuite-pick-video".into())
            .spawn(move || {
                while let Ok(mut request) = request_rx.recv() {
                    // Coalesce bursty navigation: skip stale Play/Stop requests already queued.
                    while let Ok(newer) = request_rx.try_recv() {
                        request = newer;
                        if matches!(request, Request::Shutdown) {
                            break;
                        }
                    }
                    match request {
                        Request::Play {
                            generation,
                            path,
                            max_edge,
                        } => {
                            if worker_generation.load(Ordering::Relaxed) != generation {
                                continue;
                            }
                            play_video(
                                &ctx,
                                generation,
                                path,
                                max_edge,
                                VideoWorkerSink {
                                    current_generation: &worker_generation,
                                    shared_child: &worker_child,
                                    frame_tx: &frame_tx,
                                    status_tx: &status_tx,
                                },
                            );
                        }
                        Request::Stop => {}
                        Request::Shutdown => break,
                    }
                }
            })?;

        Ok(Self {
            request_tx,
            frame_rx,
            status_rx,
            child,
            generation,
        })
    }

    pub(super) fn play(&self, path: PathBuf, max_edge: u32) -> u64 {
        self.stop();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.request_tx.send(Request::Play {
            generation,
            path,
            max_edge,
        });
        generation
    }

    pub(super) fn stop(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        if let Some(child) = self.child.lock().as_mut() {
            let _ = child.kill();
        }
        let _ = self.request_tx.send(Request::Stop);
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub(super) fn poll_frames(&self) -> Vec<VideoFrame> {
        self.frame_rx.try_iter().collect()
    }

    pub(super) fn poll_status(&self) -> Vec<VideoStatus> {
        self.status_rx.try_iter().collect()
    }
}

impl Drop for VideoPlayback {
    fn drop(&mut self) {
        self.stop();
        let _ = self.request_tx.send(Request::Shutdown);
    }
}

struct VideoWorkerSink<'a> {
    current_generation: &'a AtomicU64,
    shared_child: &'a Mutex<Option<Child>>,
    frame_tx: &'a Sender<VideoFrame>,
    status_tx: &'a Sender<VideoStatus>,
}

fn play_video(
    ctx: &egui::Context,
    generation: u64,
    path: PathBuf,
    max_edge: u32,
    sink: VideoWorkerSink<'_>,
) {
    let VideoWorkerSink {
        current_generation,
        shared_child,
        frame_tx,
        status_tx,
    } = sink;
    let result = (|| {
        if current_generation.load(Ordering::Relaxed) != generation {
            return Ok(());
        }
        let (width, height, duration) = probe_video(&path, shared_child)?;
        if current_generation.load(Ordering::Relaxed) != generation {
            return Ok(());
        }
        let scale = (max_edge as f64 / width as f64)
            .min(max_edge as f64 / height as f64)
            .min(1.0);
        let output_width = ((width as f64 * scale).round() as u32).max(1);
        let output_height = ((height as f64 * scale).round() as u32).max(1);
        let ffmpeg = find_ffmpeg()?;
        let mut command = Command::new(ffmpeg);
        command
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-re",
                "-i",
            ])
            .arg(&path)
            .args(["-an", "-vf"])
            .arg(format!(
                "scale={output_width}:{output_height}:flags=bilinear"
            ))
            .args([
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                // `-vsync` was removed in FFmpeg 9.0; `-fps_mode passthrough` works on FFmpeg 5.1+.
                "-fps_mode",
                "passthrough",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_hidden_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|error| format!("Failed to start FFmpeg: {error}"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "FFmpeg did not provide a video output stream".to_string())?;
        let stderr_handle = child.stderr.take().map(spawn_capped_stderr_reader);
        *shared_child.lock() = Some(child);

        let _ = status_tx.send(VideoStatus::Ready {
            generation,
            duration,
        });
        let frame_size = output_width as usize * output_height as usize * 4;
        let mut emitted_frames = false;
        loop {
            let mut rgba = vec![0; frame_size];
            if stdout.read_exact(&mut rgba).is_err() {
                break;
            }
            if current_generation.load(Ordering::Relaxed) != generation {
                break;
            }
            emitted_frames = true;
            let frame = DecodedFrame {
                path: path.clone(),
                width: output_width,
                height: output_height,
                source_width: width,
                source_height: height,
                tier: DecodeTier::Preview,
                rgba: Arc::new(rgba),
                decode_ms: 0.0,
                source_kind: "Video".to_string(),
                stats: None,
                exif: None,
            };
            let _ = frame_tx.try_send(VideoFrame { generation, frame });
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let exit_status = shared_child
            .lock()
            .take()
            .and_then(|mut process| process.wait().ok());
        let stderr_text = stderr_handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if !emitted_frames
            && current_generation.load(Ordering::Relaxed) == generation
            && exit_status.is_some_and(|status| !status.success())
        {
            let detail = if stderr_text.is_empty() {
                "FFmpeg exited without producing video frames".to_string()
            } else {
                format!("FFmpeg failed to play video: {stderr_text}")
            };
            return Err(detail);
        }
        Ok(())
    })();

    if let Err(message) = result {
        let _ = status_tx.send(VideoStatus::Failed {
            generation,
            message,
        });
        return;
    }
    if current_generation.load(Ordering::Relaxed) == generation {
        let _ = status_tx.send(VideoStatus::Ended { generation });
        ctx.request_repaint();
    }
}

fn probe_video(
    path: &Path,
    shared_child: &Mutex<Option<Child>>,
) -> Result<(u32, u32, Option<f64>), String> {
    let ffprobe = find_ffprobe()?;
    let mut command = Command::new(ffprobe);
    command
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,duration:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Failed to run FFprobe: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "FFprobe did not provide stdout".to_string())?;
    let stderr_handle = child.stderr.take().map(spawn_capped_stderr_reader);
    *shared_child.lock() = Some(child);

    let mut stdout_bytes = Vec::new();
    let read_res = stdout.read_to_end(&mut stdout_bytes);
    let exit_status = shared_child
        .lock()
        .take()
        .and_then(|mut process| process.wait().ok());
    let stderr_text = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if let Err(error) = read_res {
        return Err(format!("Failed to read FFprobe output: {error}"));
    }
    if !exit_status.is_some_and(|status| status.success()) {
        return Err(format!("FFprobe could not read this video: {stderr_text}"));
    }
    let data: Value = serde_json::from_slice(&stdout_bytes)
        .map_err(|error| format!("FFprobe returned invalid metadata: {error}"))?;
    let stream = data
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| streams.first())
        .ok_or_else(|| "No video stream was found in the selected file".to_string())?;
    let width = stream
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| "Video stream has an invalid width".to_string())?;
    let height = stream
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| "Video stream has an invalid height".to_string())?;
    let duration = stream
        .get("duration")
        .and_then(Value::as_str)
        .or_else(|| data.get("format")?.get("duration")?.as_str())
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0);
    Ok((width, height, duration))
}

fn spawn_capped_stderr_reader(
    mut stderr: std::process::ChildStderr,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        const MAX_STDERR_BYTES: usize = 8192;
        let mut captured = Vec::new();
        let mut scratch = [0_u8; 1024];
        while let Ok(read) = stderr.read(&mut scratch) {
            if read == 0 {
                break;
            }
            let remaining = MAX_STDERR_BYTES.saturating_sub(captured.len());
            if remaining > 0 {
                captured.extend_from_slice(&scratch[..read.min(remaining)]);
            }
        }
        String::from_utf8_lossy(&captured).trim().to_string()
    })
}

fn configure_hidden_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn find_ffmpeg() -> Result<PathBuf, String> {
    find_program("RAWSUITE_FFMPEG", "ffmpeg")
}

fn find_ffprobe() -> Result<PathBuf, String> {
    if let Some(ffmpeg) = std::env::var_os("RAWSUITE_FFMPEG") {
        let mut sibling = PathBuf::from(ffmpeg);
        sibling.set_file_name(if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        });
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    find_program("RAWSUITE_FFPROBE", "ffprobe")
}

fn find_program(override_var: &str, name: &str) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(override_var).map(PathBuf::from)
        && path.is_file()
    {
        return Ok(path);
    }
    let executable = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Some(path) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(&executable))
        .find(|path| path.is_file())
    {
        return Ok(path);
    }
    Err(format!(
        "{name} was not found. Install FFmpeg and add it to PATH, or configure RAWSUITE_{}.",
        name.to_ascii_uppercase()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn playback_decodes_frames_when_ffmpeg_is_available() {
        let Ok(ffmpeg) = find_ffmpeg() else {
            return;
        };
        if find_ffprobe().is_err() {
            return;
        }
        let path = std::env::temp_dir().join(format!(
            "rawsuite-pick-video-test-{}.avi",
            std::process::id()
        ));
        let generated = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x48:d=1:r=2",
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
                "-y",
            ])
            .arg(&path)
            .status()
            .expect("run ffmpeg test fixture generator");
        assert!(generated.success());

        let playback = VideoPlayback::new(egui::Context::default()).expect("start worker");
        let generation = playback.play(path.clone(), 128);
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut statuses = Vec::new();
        let frame = loop {
            if let Some(frame) = playback.poll_frames().into_iter().next() {
                break Some(frame);
            }
            for status in playback.poll_status() {
                match &status {
                    VideoStatus::Failed { message, .. } => {
                        statuses.push(format!("Failed: {message}"));
                        break;
                    }
                    VideoStatus::Ended { .. } => {
                        statuses.push("Ended".to_string());
                    }
                    VideoStatus::Ready { duration, .. } => {
                        statuses.push(format!("Ready(duration={duration:?})"));
                    }
                }
            }
            if statuses.iter().any(|s| s.starts_with("Failed:") || s == "Ended") {
                if let Some(frame) = playback.poll_frames().into_iter().next() {
                    break Some(frame);
                }
                break None;
            }
            if Instant::now() >= deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(20));
        };
        playback.stop();
        drop(playback);
        let _ = std::fs::remove_file(&path);

        let frame = frame.unwrap_or_else(|| {
            panic!("video decoder should produce a frame (statuses: {statuses:?})")
        });
        assert_eq!(frame.generation, generation);
        assert_eq!(frame.frame.width, 64);
        assert_eq!(frame.frame.height, 48);
        assert_eq!(frame.frame.rgba.len(), 64 * 48 * 4);
    }
}
