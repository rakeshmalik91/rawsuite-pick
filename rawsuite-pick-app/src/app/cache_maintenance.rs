use crossbeam_channel::{Receiver, Sender, unbounded};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

const MIN_AGE_DAYS: u32 = 1;
const MAX_AGE_DAYS: u32 = 365;
const MIN_SIZE_MB: u32 = 256;
const MAX_SIZE_MB: u32 = 16_384;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheSettings {
    pub max_age_days: u32,
    pub max_size_mb: u32,
}

impl CacheSettings {
    pub fn new(max_age_days: u32, max_size_mb: u32) -> Self {
        Self {
            max_age_days: max_age_days.clamp(MIN_AGE_DAYS, MAX_AGE_DAYS),
            max_size_mb: max_size_mb.clamp(MIN_SIZE_MB, MAX_SIZE_MB),
        }
    }

    fn max_size_bytes(self) -> u64 {
        u64::from(self.max_size_mb) * 1024 * 1024
    }
}

#[derive(Debug)]
pub enum Command {
    SettingsChanged(CacheSettings),
    CleanNow,
}

#[derive(Debug)]
pub struct Event {
    pub notify: bool,
    pub result: Result<CleanupReport, String>,
}

#[derive(Debug, Default)]
pub struct CleanupReport {
    pub removed_files: usize,
    pub removed_bytes: u64,
    pub remaining_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheKind {
    Thumbnail,
    AiGrouping,
}

#[derive(Debug)]
struct CacheEntry {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

pub fn start_worker(
    thumbnail_cache_dir: PathBuf,
    sessions_dir: PathBuf,
    settings: CacheSettings,
) -> (Sender<Command>, Receiver<Event>) {
    let (command_tx, command_rx) = unbounded();
    let (event_tx, event_rx) = unbounded();

    thread::spawn(move || {
        let paths = [
            (thumbnail_cache_dir, CacheKind::Thumbnail),
            (sessions_dir, CacheKind::AiGrouping),
        ];
        let mut settings = settings;

        run_and_send(&paths, settings, false, &event_tx);
        loop {
            match command_rx.recv_timeout(CLEANUP_INTERVAL) {
                Ok(Command::SettingsChanged(new_settings)) => {
                    settings = new_settings;
                    run_and_send(&paths, settings, false, &event_tx);
                }
                Ok(Command::CleanNow) => run_and_send(&paths, settings, true, &event_tx),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    run_and_send(&paths, settings, false, &event_tx);
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    (command_tx, event_rx)
}

fn run_and_send(
    paths: &[(PathBuf, CacheKind)],
    settings: CacheSettings,
    notify: bool,
    event_tx: &Sender<Event>,
) {
    let result = cleanup_cache(paths, settings).map_err(|error| error.to_string());
    let _ = event_tx.send(Event { notify, result });
}

fn cleanup_cache(
    paths: &[(PathBuf, CacheKind)],
    settings: CacheSettings,
) -> io::Result<CleanupReport> {
    let settings = CacheSettings::new(settings.max_age_days, settings.max_size_mb);
    let mut entries = Vec::new();
    for (directory, kind) in paths {
        entries.extend(read_cache_entries(directory, *kind)?);
    }

    let now = SystemTime::now();
    let age_cutoff = now
        .checked_sub(Duration::from_secs(
            u64::from(settings.max_age_days) * 24 * 60 * 60,
        ))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let (to_remove, remaining_bytes) = plan_cleanup(entries, age_cutoff, settings.max_size_bytes());

    let mut report = CleanupReport {
        remaining_bytes,
        ..CleanupReport::default()
    };
    for entry in to_remove {
        fs::remove_file(&entry.path)?;
        report.removed_files += 1;
        report.removed_bytes = report.removed_bytes.saturating_add(entry.size);
    }
    Ok(report)
}

fn read_cache_entries(directory: &Path, kind: CacheKind) -> io::Result<Vec<CacheEntry>> {
    let read_dir = match fs::read_dir(directory) {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry?;
        if !entry.file_type()?.is_file() || !is_managed_file(&entry.path(), kind) {
            continue;
        }
        let metadata = entry.metadata()?;
        entries.push(CacheEntry {
            path: entry.path(),
            size: metadata.len(),
            modified: metadata.modified()?,
        });
    }
    Ok(entries)
}

fn is_managed_file(path: &Path, kind: CacheKind) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    match kind {
        CacheKind::Thumbnail => path.extension().is_some_and(|ext| ext == "scj"),
        CacheKind::AiGrouping => name.ends_with(".ai.json"),
    }
}

fn plan_cleanup(
    mut entries: Vec<CacheEntry>,
    age_cutoff: SystemTime,
    max_size_bytes: u64,
) -> (Vec<CacheEntry>, u64) {
    entries.sort_by_key(|entry| entry.modified);
    let mut remaining_bytes = entries
        .iter()
        .fold(0u64, |total, entry| total.saturating_add(entry.size));
    let mut to_remove = Vec::new();
    let mut retained = Vec::new();

    for entry in entries {
        if entry.modified < age_cutoff {
            remaining_bytes = remaining_bytes.saturating_sub(entry.size);
            to_remove.push(entry);
        } else {
            retained.push(entry);
        }
    }

    for entry in retained {
        if remaining_bytes > max_size_bytes {
            remaining_bytes = remaining_bytes.saturating_sub(entry.size);
            to_remove.push(entry);
        }
    }
    (to_remove, remaining_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

    fn temporary_directory() -> PathBuf {
        let id = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "rawsuite-pick-cache-test-{}-{id}",
            std::process::id()
        ))
    }

    fn entry(name: &str, size: u64, modified: SystemTime) -> CacheEntry {
        CacheEntry {
            path: PathBuf::from(name),
            size,
            modified,
        }
    }

    #[test]
    fn cleanup_plan_removes_oldest_until_age_and_size_limits_are_met() {
        let now = SystemTime::now();
        let cutoff = now - Duration::from_secs(30 * 24 * 60 * 60);
        let entries = vec![
            entry("old.scj", 10, cutoff - Duration::from_secs(1)),
            entry("older.ai.json", 20, cutoff - Duration::from_secs(60)),
            entry("newest.scj", 40, now),
            entry("older-but-new.scj", 30, now - Duration::from_secs(10)),
        ];

        let (removed, remaining) = plan_cleanup(entries, cutoff, 50);

        assert_eq!(removed.len(), 3);
        assert_eq!(remaining, 40);
        assert!(removed.iter().any(|entry| {
            entry.path.file_name().and_then(|name| name.to_str()) == Some("old.scj")
        }));
        assert!(removed.iter().any(|entry| {
            entry.path.file_name().and_then(|name| name.to_str()) == Some("older.ai.json")
        }));
        assert!(removed.iter().any(|entry| {
            entry.path.file_name().and_then(|name| name.to_str()) == Some("older-but-new.scj")
        }));
    }

    #[test]
    fn only_managed_files_are_selected_for_cleanup() {
        let directory = temporary_directory();
        fs::create_dir_all(&directory).unwrap();
        for name in [
            "thumb.scj",
            "folder.ai.json",
            "folder.json",
            ".rawsuite-pick-ai.json",
            "other.tmp",
        ] {
            fs::write(directory.join(name), b"cache").unwrap();
        }

        let thumbnails = read_cache_entries(&directory, CacheKind::Thumbnail).unwrap();
        let ai_cache = read_cache_entries(&directory, CacheKind::AiGrouping).unwrap();

        assert_eq!(thumbnails.len(), 1);
        assert_eq!(ai_cache.len(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn settings_are_clamped_to_ui_limits() {
        assert_eq!(
            CacheSettings::new(0, 0),
            CacheSettings {
                max_age_days: MIN_AGE_DAYS,
                max_size_mb: MIN_SIZE_MB
            }
        );
        assert_eq!(
            CacheSettings::new(u32::MAX, u32::MAX),
            CacheSettings {
                max_age_days: MAX_AGE_DAYS,
                max_size_mb: MAX_SIZE_MB
            }
        );
    }
}
