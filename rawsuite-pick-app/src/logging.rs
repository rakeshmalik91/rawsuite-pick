use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const FREEZE_THRESHOLD: Duration = Duration::from_secs(8);
pub const MAX_LAUNCH_LOGS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogDirs {
    pub logs_dir: PathBuf,
    pub crashes_dir: PathBuf,
    pub freezes_dir: PathBuf,
}

impl LogDirs {
    pub fn ensure(base_dir: &Path) -> Self {
        let logs_dir = base_dir.join("logs");
        let crashes_dir = logs_dir.join("crashes");
        let freezes_dir = logs_dir.join("freezes");
        let _ = fs::create_dir_all(&crashes_dir);
        let _ = fs::create_dir_all(&freezes_dir);
        Self {
            logs_dir,
            crashes_dir,
            freezes_dir,
        }
    }
}

pub fn format_utc_stamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    format!("{year:04}{month:02}{day:02}-{hour:02}{min:02}{sec:02}")
}

/// Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn create_launch_log_path(logs_dir: &Path, prefix: &str, max_files: usize) -> PathBuf {
    let _ = fs::create_dir_all(logs_dir);
    let stamp = format_utc_stamp(SystemTime::now());
    let pid = std::process::id();
    let keep_existing = max_files.saturating_sub(1);
    prune_old_launch_logs(logs_dir, prefix, keep_existing);
    logs_dir.join(format!("{prefix}-{stamp}-{pid}.log"))
}

pub fn prune_old_launch_logs(logs_dir: &Path, prefix: &str, keep: usize) {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    let name_prefix = format!("{prefix}-");
    let mut files: Vec<(std::time::SystemTime, String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&name_prefix) || !name.ends_with(".log") {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(UNIX_EPOCH);
            Some((modified, name, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if files.len() > keep {
        let remove_count = files.len() - keep;
        for (_, _, path) in files.into_iter().take(remove_count) {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn write_crash_report(
    crashes_dir: &Path,
    app_name: &str,
    version: &str,
    panic_info: &std::panic::PanicHookInfo<'_>,
) -> Option<PathBuf> {
    let _ = fs::create_dir_all(crashes_dir);
    let stamp = format_utc_stamp(SystemTime::now());
    let pid = std::process::id();
    let path = crashes_dir.join(format!("crash-{stamp}-{pid}.log"));
    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("<unnamed>");
    let backtrace = std::backtrace::Backtrace::force_capture();
    let body = format!(
        "app: {app_name}\nversion: {version}\ntimestamp_utc: {stamp}\npid: {pid}\nthread: {thread_name}\n\npanic:\n{panic_info}\n\nbacktrace:\n{backtrace}\n"
    );
    fs::write(&path, body).ok().map(|()| path)
}

pub fn write_freeze_report(
    freezes_dir: &Path,
    app_name: &str,
    version: &str,
    stall: Duration,
) -> Option<PathBuf> {
    let _ = fs::create_dir_all(freezes_dir);
    let stamp = format_utc_stamp(SystemTime::now());
    let pid = std::process::id();
    let path = freezes_dir.join(format!("freeze-{stamp}-{pid}.log"));
    let body = format!(
        "app: {app_name}\nversion: {version}\ntimestamp_utc: {stamp}\npid: {pid}\nstall_ms: {}\nstall_secs: {:.2}\n",
        stall.as_millis(),
        stall.as_secs_f64()
    );
    fs::write(&path, body).ok().map(|()| path)
}

struct WatchdogState {
    in_frame: AtomicBool,
    frame_start_ms: AtomicU64,
    reported_this_frame: AtomicBool,
    stop: AtomicBool,
}

#[derive(Clone)]
pub struct FreezeWatchdog {
    state: Arc<WatchdogState>,
    _handle: Option<Arc<WatchdogJoin>>,
}

struct WatchdogJoin(Option<JoinHandle<()>>);

impl Drop for WatchdogJoin {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}

pub struct FrameGuard {
    state: Arc<WatchdogState>,
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        self.state.in_frame.store(false, Ordering::Release);
        self.state
            .reported_this_frame
            .store(false, Ordering::Release);
    }
}

impl FreezeWatchdog {
    pub fn start(
        freezes_dir: PathBuf,
        app_name: &'static str,
        version: &'static str,
        threshold: Duration,
    ) -> Self {
        let state = Arc::new(WatchdogState {
            in_frame: AtomicBool::new(false),
            frame_start_ms: AtomicU64::new(0),
            reported_this_frame: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let bg = Arc::clone(&state);
        let handle = std::thread::Builder::new()
            .name("freeze-watchdog".into())
            .spawn(move || {
                let threshold_ms = threshold.as_millis() as u64;
                while !bg.stop.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(500));
                    if bg.stop.load(Ordering::Acquire) {
                        break;
                    }
                    if bg.in_frame.load(Ordering::Acquire)
                        && !bg.reported_this_frame.load(Ordering::Acquire)
                    {
                        let start = bg.frame_start_ms.load(Ordering::Acquire);
                        let elapsed = now_millis().saturating_sub(start);
                        if start > 0 && elapsed >= threshold_ms {
                            bg.reported_this_frame.store(true, Ordering::Release);
                            let stall = Duration::from_millis(elapsed);
                            if let Some(path) =
                                write_freeze_report(&freezes_dir, app_name, version, stall)
                            {
                                tracing::warn!(
                                    "UI frame stall detected ({:.1}s); freeze report written to {}",
                                    stall.as_secs_f64(),
                                    path.display()
                                );
                            }
                        }
                    }
                }
            })
            .ok();
        Self {
            state,
            _handle: handle.map(|h| Arc::new(WatchdogJoin(Some(h)))),
        }
    }

    pub fn begin_frame(&self) -> FrameGuard {
        self.state
            .frame_start_ms
            .store(now_millis(), Ordering::Release);
        self.state
            .reported_this_frame
            .store(false, Ordering::Release);
        self.state.in_frame.store(true, Ordering::Release);
        FrameGuard {
            state: Arc::clone(&self.state),
        }
    }
}

impl Drop for FreezeWatchdog {
    fn drop(&mut self) {
        if Arc::strong_count(&self.state) <= 2 {
            self.state.stop.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_creates_logs_crashes_and_freezes_dirs() {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_log_dirs_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let dirs = LogDirs::ensure(&dir);
        assert!(dirs.logs_dir.is_dir());
        assert!(dirs.crashes_dir.is_dir());
        assert!(dirs.freezes_dir.is_dir());
        assert_eq!(dirs.crashes_dir, dirs.logs_dir.join("crashes"));
        assert_eq!(dirs.freezes_dir, dirs.logs_dir.join("freezes"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_utc_stamp_matches_known_epoch_date() {
        assert_eq!(format_utc_stamp(UNIX_EPOCH), "19700101-000000");
        let t = UNIX_EPOCH + Duration::from_secs(1_766_156_856);
        let stamp = format_utc_stamp(t);
        assert_eq!(stamp.len(), 15);
        assert!(stamp.contains('-'));
    }

    #[test]
    fn write_freeze_report_creates_file_in_freezes_dir() {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_freeze_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = write_freeze_report(
            &dir,
            "RawSuite: Pick",
            "0.1.0",
            Duration::from_millis(9250),
        )
        .expect("freeze report written");
        assert!(path.exists());
        assert!(path.starts_with(&dir));
        let text = fs::read_to_string(&path).expect("read freeze report");
        assert!(text.contains("stall_ms: 9250"));
        assert!(text.contains("RawSuite: Pick"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_old_launch_logs_retains_newest_ten_and_ignores_subdirs() {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_launch_logs_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let dirs = LogDirs::ensure(&dir);
        for i in 0..12u32 {
            let path = dirs
                .logs_dir
                .join(format!("rawsuite-pick-20261220-0000{i:02}-1.log"));
            fs::write(&path, format!("log {i}")).expect("write log");
        }
        let crash = dirs.crashes_dir.join("crash-keep.log");
        fs::write(&crash, "crash").expect("write crash");

        let new_path = create_launch_log_path(&dirs.logs_dir, "rawsuite-pick", MAX_LAUNCH_LOGS);
        fs::write(&new_path, "current").expect("write current");

        let remaining: Vec<_> = fs::read_dir(&dirs.logs_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_file())
            .collect();
        assert_eq!(remaining.len(), MAX_LAUNCH_LOGS);
        assert!(crash.exists(), "crashes/ files must not be pruned");
        assert!(
            !dirs
                .logs_dir
                .join("rawsuite-pick-20261220-000000-1.log")
                .exists()
        );
        assert!(
            !dirs
                .logs_dir
                .join("rawsuite-pick-20261220-000002-1.log")
                .exists()
        );
        assert!(
            dirs.logs_dir
                .join("rawsuite-pick-20261220-000011-1.log")
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
