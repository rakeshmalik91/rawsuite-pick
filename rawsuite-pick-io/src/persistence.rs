//! Non-destructive session persistence (flags, star ratings, preferences, and trash history)
//! stored in OS-standard local app data, plus optional XMP sidecar export.

use directories::{BaseDirs, ProjectDirs};
use rawsuite_pick_core::model::{CullFlag, ImageEntry, SortMode, TrashLogEntry, ViewMode};
use rawsuite_pick_core::{
    EyeHeadRoi, GroupingMode, GroupingResult, SharpnessBreakdown, SimilaritySensitivity,
    SubjectDetection,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

fn default_true() -> bool {
    true
}

fn default_window_size() -> [f32; 2] {
    [1440.0, 920.0]
}

fn default_inspector_width() -> f32 {
    275.0
}

fn default_folder_tree_width() -> f32 {
    220.0
}

fn default_filmstrip_height() -> f32 {
    116.0
}

fn default_grouping_burst_gap_ms() -> i64 {
    4000
}

fn default_grouping_pick_count() -> usize {
    1
}

fn default_grouping_custom_thresh() -> f32 {
    0.90
}

pub const DEFAULT_FULLSCREEN_PANEL_OPACITY: f32 = 0.50;

fn default_fullscreen_panel_opacity() -> f32 {
    DEFAULT_FULLSCREEN_PANEL_OPACITY
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThumbDoubleClickTarget {
    #[default]
    RawSuiteDevelop,
    Lightroom,
    Gimp,
    LoupeView,
}

/// Persisted open state, position, and size of a single floating fullscreen panel.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct FullscreenPanelGeometry {
    pub open: bool,
    #[serde(default)]
    pub collapsed: bool,
    pub pos: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
}

/// Persisted state, position, and size of all floating fullscreen panels.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct FullscreenPanelsState {
    pub folders: FullscreenPanelGeometry,
    pub inspector: FullscreenPanelGeometry,
    pub filmstrip: FullscreenPanelGeometry,
    pub tabs: FullscreenPanelGeometry,
    pub controls_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub controls_collapsed: bool,
}

/// Global user profile stored in the user's home directory (`~/.rawsuite-pick/profile.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserProfile {
    #[serde(default = "default_window_size")]
    pub window_size: [f32; 2],
    #[serde(default)]
    pub window_pos: Option<[f32; 2]>,
    #[serde(default = "default_true")]
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default = "default_true")]
    pub show_tab_bar: bool,
    #[serde(default = "default_true")]
    pub show_top_toolbar: bool,
    #[serde(default = "default_true")]
    pub show_filmstrip: bool,
    #[serde(default = "default_true")]
    pub show_action_dock: bool,
    #[serde(default = "default_true")]
    pub show_inspector: bool,
    #[serde(default = "default_true")]
    pub show_folder_tree: bool,
    #[serde(default = "default_true")]
    pub show_focus_point: bool,
    #[serde(default = "default_inspector_width")]
    pub inspector_width: f32,
    #[serde(default = "default_folder_tree_width")]
    pub folder_tree_width: f32,
    #[serde(default = "default_filmstrip_height")]
    pub filmstrip_height: f32,
    #[serde(default = "default_true")]
    pub auto_advance: bool,
    #[serde(default)]
    pub view_mode: ViewMode,
    #[serde(default)]
    pub sort_mode: SortMode,
    #[serde(default)]
    pub last_opened_folders: Vec<PathBuf>,
    #[serde(default)]
    pub last_opened_files: Vec<Option<String>>,
    #[serde(default)]
    pub active_folder_index: usize,
    #[serde(default)]
    pub rawsuite_develop_path: Option<PathBuf>,
    #[serde(default)]
    pub rawsuite_starstacker_path: Option<PathBuf>,
    #[serde(default)]
    pub lightroom_path: Option<PathBuf>,
    #[serde(default)]
    pub gimp_path: Option<PathBuf>,
    #[serde(default)]
    pub subject_tracking_zoom: bool,
    #[serde(default)]
    pub thumb_double_click_app: ThumbDoubleClickTarget,
    #[serde(default)]
    pub load_full_res_on_zoom: bool,
    #[serde(default)]
    pub swipe_navigation_enabled: bool,
    #[serde(default)]
    pub section_open_states: BTreeMap<String, bool>,
    #[serde(default)]
    pub fullscreen_panels: FullscreenPanelsState,
    #[serde(default = "default_fullscreen_panel_opacity")]
    pub fullscreen_panel_opacity: f32,
    #[serde(default = "default_true")]
    pub store_culling_data_in_working_folder: bool,
    #[serde(default)]
    pub grouping_mode: GroupingMode,
    #[serde(default = "default_grouping_burst_gap_ms")]
    pub grouping_burst_gap_ms: i64,
    #[serde(default = "default_true")]
    pub grouping_pick_sharpest: bool,
    #[serde(default = "default_grouping_pick_count")]
    pub grouping_pick_count: usize,
    #[serde(default)]
    pub grouping_sensitivity: SimilaritySensitivity,
    #[serde(default = "default_grouping_custom_thresh")]
    pub grouping_custom_thresh: f32,
    #[serde(default = "default_true")]
    pub grouping_include_ungrouped: bool,
    #[serde(default)]
    pub export_settings: crate::export::ExportSettings,
    /// Automatically check GitHub Releases for a newer version at startup (throttled to once a day).
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Unix timestamp (seconds) of the last update check, for throttling automatic checks.
    #[serde(default)]
    pub last_update_check_unix: u64,
    /// File extensions (with leading dot) the user selected for opening in
    /// RawSuite: Pick and for the "View in RawSuite: Pick" context menu.
    /// `None` (never customized) means all supported extensions.
    #[serde(default)]
    pub associated_extensions: Option<Vec<String>>,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            window_size: default_window_size(),
            window_pos: None,
            maximized: true,
            fullscreen: false,
            show_tab_bar: true,
            show_top_toolbar: true,
            show_filmstrip: true,
            show_action_dock: true,
            show_inspector: true,
            show_folder_tree: true,
            show_focus_point: true,
            inspector_width: default_inspector_width(),
            folder_tree_width: default_folder_tree_width(),
            filmstrip_height: default_filmstrip_height(),
            auto_advance: true,
            view_mode: ViewMode::Loupe,
            sort_mode: SortMode::FileName,
            last_opened_folders: Vec::new(),
            last_opened_files: Vec::new(),
            active_folder_index: 0,
            rawsuite_develop_path: None,
            rawsuite_starstacker_path: None,
            lightroom_path: None,
            gimp_path: None,
            subject_tracking_zoom: false,
            thumb_double_click_app: ThumbDoubleClickTarget::RawSuiteDevelop,
            load_full_res_on_zoom: false,
            swipe_navigation_enabled: false,
            section_open_states: BTreeMap::new(),
            fullscreen_panels: FullscreenPanelsState::default(),
            fullscreen_panel_opacity: default_fullscreen_panel_opacity(),
            store_culling_data_in_working_folder: true,
            grouping_mode: GroupingMode::BurstAndVisualSimilarity,
            grouping_burst_gap_ms: default_grouping_burst_gap_ms(),
            grouping_pick_sharpest: true,
            grouping_pick_count: default_grouping_pick_count(),
            grouping_sensitivity: SimilaritySensitivity::Balanced,
            grouping_custom_thresh: default_grouping_custom_thresh(),
            grouping_include_ungrouped: true,
            export_settings: crate::export::ExportSettings::default(),
            auto_check_updates: true,
            last_update_check_unix: 0,
            associated_extensions: None,
        }
    }
}

/// Searches sibling project folders, executable directory, PATH, and standard install locations
/// for a RawSuite executable.
fn autodetect_rawsuite_app_path(repository: &str, _install_directory: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{repository}.exe")
    } else {
        repository.to_string()
    };

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cur_exe) = std::env::current_exe() {
        let mut p = cur_exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            if let Some(dir) = p {
                roots.push(dir.clone());
                p = dir.parent().map(Path::to_path_buf);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            roots.push(parent.to_path_buf());
        }
    }

    for root in &roots {
        for candidate in [
            root.join(&exe_name),
            root.join(repository).join("target/release").join(&exe_name),
            root.join(repository).join("target/debug").join(&exe_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for env_key in ["LOCALAPPDATA", "ProgramFiles"] {
            if let Some(base) = std::env::var_os(env_key) {
                let candidate = PathBuf::from(base).join(_install_directory).join(&exe_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let candidate = PathBuf::from(format!("/Applications/{_install_directory}.app/Contents/MacOS"))
            .join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let candidate = PathBuf::from(home).join(".local/bin").join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for dir in ["/usr/local/bin", "/usr/bin"] {
            let candidate = PathBuf::from(dir).join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Finds the RawSuite: Develop executable.
pub fn autodetect_rawsuite_develop_path() -> Option<PathBuf> {
    autodetect_rawsuite_app_path("rawsuite-develop", "RawSuiteDevelop")
}

/// Finds the RawSuite - StarStacker desktop executable.
pub fn autodetect_rawsuite_starstacker_path() -> Option<PathBuf> {
    autodetect_rawsuite_app_path("rawsuite-starstacker", "RawSuiteStarStacker")
}

/// Searches standard Adobe Lightroom Classic / Lightroom install locations.
pub fn autodetect_lightroom_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_key) {
                let root = PathBuf::from(base);
                for candidate in [
                    root.join("Adobe/Adobe Lightroom Classic/Lightroom.exe"),
                    root.join("Adobe/Adobe Lightroom/lightroom.exe"),
                    root.join("Adobe/Adobe Lightroom CC/lightroom.exe"),
                ] {
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            Path::new(
                "/Applications/Adobe Lightroom Classic/Adobe Lightroom Classic.app/Contents/MacOS/Adobe Lightroom Classic",
            ),
            Path::new(
                "/Applications/Adobe Lightroom CC/Adobe Lightroom.app/Contents/MacOS/Adobe Lightroom",
            ),
        ] {
            if candidate.is_file() {
                return Some(candidate.to_path_buf());
            }
        }
    }
    None
}

/// Searches standard GIMP install locations and PATH.
pub fn autodetect_gimp_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_key) {
                let root = PathBuf::from(base);
                for candidate in [
                    root.join("GIMP 3/bin/gimp-3.exe"),
                    root.join("GIMP 3/bin/gimp.exe"),
                    root.join("GIMP 2/bin/gimp-2.10.exe"),
                    root.join("GIMP 2/bin/gimp-2.12.exe"),
                    root.join("Programs/GIMP 3/bin/gimp-3.exe"),
                    root.join("Programs/GIMP 2/bin/gimp-2.10.exe"),
                    root.join("Microsoft/WindowsApps/gimp-3.exe"),
                    root.join("Microsoft/WindowsApps/gimp.exe"),
                ] {
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for bin in ["gimp-3.exe", "gimp.exe", "gimp-2.10.exe"] {
                    let candidate = dir.join(bin);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        if let Some(found) = autodetect_windows_store_gimp() {
            return Some(found);
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            Path::new("/Applications/GIMP.app/Contents/MacOS/gimp"),
            Path::new("/Applications/GIMP-2.10.app/Contents/MacOS/gimp"),
        ] {
            if candidate.is_file() {
                return Some(candidate.to_path_buf());
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for candidate in [
            Path::new("/usr/bin/gimp"),
            Path::new("/usr/local/bin/gimp"),
            Path::new("/snap/bin/gimp"),
        ] {
            if candidate.is_file() {
                return Some(candidate.to_path_buf());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn autodetect_windows_store_gimp() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, REG_SZ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
        RegQueryValueExW,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR};

    let packages_key = HSTRING::from(
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
    );
    let mut h_packages = Default::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &packages_key, Some(0), KEY_READ, &mut h_packages) }
        .is_err()
    {
        return None;
    }

    let mut index = 0u32;
    let mut name_buf = [0u16; 512];
    let mut found: Option<PathBuf> = None;

    loop {
        let mut name_len = name_buf.len() as u32;
        let enum_res = unsafe {
            RegEnumKeyExW(
                h_packages,
                index,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        if enum_res.is_err() {
            break;
        }
        index += 1;
        let subkey_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        if !subkey_name.to_ascii_lowercase().contains("gimp") {
            continue;
        }

        let subkey_h = HSTRING::from(&subkey_name);
        let mut h_pkg = Default::default();
        if unsafe { RegOpenKeyExW(h_packages, &subkey_h, Some(0), KEY_READ, &mut h_pkg) }.is_err() {
            continue;
        }
        let val_name = HSTRING::from("PackageRootFolder");
        let mut val_type = REG_SZ;
        let mut byte_count = 0u32;
        let size_ok = unsafe {
            RegQueryValueExW(
                h_pkg,
                PCWSTR(val_name.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut byte_count),
            )
        }
        .is_ok();
        let root_folder = if size_ok && byte_count >= 2 && val_type == REG_SZ {
            let mut bytes = vec![0u8; byte_count as usize];
            if unsafe {
                RegQueryValueExW(
                    h_pkg,
                    PCWSTR(val_name.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(bytes.as_mut_ptr()),
                    Some(&mut byte_count),
                )
            }
            .is_ok()
            {
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                Some(PathBuf::from(String::from_utf16_lossy(&units)))
            } else {
                None
            }
        } else {
            None
        };
        unsafe {
            let _ = RegCloseKey(h_pkg);
        }

        if let Some(pkg_root) = root_folder {
            for rel in [
                "VFS/ProgramFilesX64/GIMP/bin/gimp-3.exe",
                "VFS/ProgramFilesX64/GIMP/bin/gimp.exe",
                "VFS/ProgramFilesX64/GIMP/bin/gimp-2.10.exe",
                "GIMP/bin/gimp-3.exe",
                "GIMP/bin/gimp.exe",
                "gimp-3.exe",
                "gimp.exe",
            ] {
                let candidate = pkg_root.join(rel);
                if candidate.is_file() {
                    found = Some(candidate);
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
    }

    unsafe {
        let _ = RegCloseKey(h_packages);
    }
    found
}

pub fn user_profile_path() -> PathBuf {
    if let Some(base) = BaseDirs::new() {
        return base.home_dir().join(".rawsuite-pick").join("profile.json");
    }
    app_data_root().join("profile.json")
}

pub fn load_user_profile() -> UserProfile {
    let path = user_profile_path();
    if let Ok(text) = fs::read_to_string(&path)
        && let Ok(profile) = serde_json::from_str::<UserProfile>(&text) {
            return profile;
        }
    UserProfile::default()
}

pub fn save_user_profile(profile: &UserProfile) -> std::io::Result<()> {
    let path = user_profile_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(profile)?;
    fs::write(path, json)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedItemState {
    pub flag: CullFlag,
    pub rating: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSession {
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub items: HashMap<String, SavedItemState>,
    #[serde(default)]
    pub trash_history: Vec<TrashLogEntry>,
    #[serde(default = "default_true")]
    pub auto_advance: bool,
    #[serde(default)]
    pub last_selected_file: Option<String>,
}

impl Default for FolderSession {
    fn default() -> Self {
        Self {
            folder: String::new(),
            items: HashMap::new(),
            trash_history: Vec::new(),
            auto_advance: true,
            last_selected_file: None,
        }
    }
}

pub fn app_data_root() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("io", "rawsuite", "RawSuitePick") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::temp_dir().join("rawsuite-pick")
}

/// Resolves standard local data directories for sessions and disk thumbnail cache.
pub struct AppPaths {
    pub sessions_dir: PathBuf,
    pub thumb_cache_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        if let Some(proj) = ProjectDirs::from("io", "rawsuite", "RawSuitePick") {
            let data = proj.data_local_dir().to_path_buf();
            let cache = proj.cache_dir().to_path_buf();
            return Self {
                sessions_dir: data.join("sessions"),
                thumb_cache_dir: cache.join("thumbs"),
            };
        }
        let fallback = std::env::temp_dir().join("rawsuite-pick");
        Self {
            sessions_dir: fallback.join("sessions"),
            thumb_cache_dir: fallback.join("thumbs"),
        }
    }

    fn session_file_for(&self, folder: &Path) -> PathBuf {
        let canonical = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let hash = blake3::hash(canonical.to_string_lossy().as_bytes()).to_hex();
        self.sessions_dir.join(format!("{hash}.json"))
    }

    pub fn ai_cache_file_for(&self, folder: &Path) -> PathBuf {
        let canonical = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let hash = blake3::hash(canonical.to_string_lossy().as_bytes()).to_hex();
        self.sessions_dir.join(format!("{hash}.ai.json"))
    }
}

pub const AI_CACHE_VERSION: u32 = 2;
pub const WORKING_FOLDER_AI_CACHE_FILE: &str = ".rawsuite-pick-ai.json";

/// Path to the per-folder AI feature & grouping cache stored directly in the working folder.
pub fn working_folder_ai_cache_file(folder: &Path) -> PathBuf {
    folder.join(WORKING_FOLDER_AI_CACHE_FILE)
}

/// Cached per-image AI visual embedding, subject/eye detections, and sharpness breakdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiImageFeatures {
    pub fingerprint: String,
    pub dhash: u64,
    pub embedding: Vec<f32>,
    pub subjects: Vec<SubjectDetection>,
    pub eye_heads: Vec<EyeHeadRoi>,
    pub breakdown: SharpnessBreakdown,
}

/// Persistent per-folder AI feature & grouping cache stored in `sessions_dir`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderAiCache {
    pub version: u32,
    pub folder: String,
    #[serde(default)]
    pub features: HashMap<String, AiImageFeatures>,
    #[serde(default)]
    pub last_grouping: Option<GroupingResult>,
}

impl Default for FolderAiCache {
    fn default() -> Self {
        Self {
            version: AI_CACHE_VERSION,
            folder: String::new(),
            features: HashMap::new(),
            last_grouping: None,
        }
    }
}

pub fn load_folder_ai_cache(paths: &AppPaths, folder: &Path) -> FolderAiCache {
    load_folder_ai_cache_with_mode(paths, folder, false)
}

pub fn load_folder_ai_cache_with_mode(
    paths: &AppPaths,
    folder: &Path,
    store_in_working_folder: bool,
) -> FolderAiCache {
    if store_in_working_folder {
        let local_file = working_folder_ai_cache_file(folder);
        if let Ok(text) = fs::read_to_string(&local_file)
            && let Ok(cache) = serde_json::from_str::<FolderAiCache>(&text)
            && cache.version == AI_CACHE_VERSION
        {
            return cache;
        }
    }
    let file = paths.ai_cache_file_for(folder);
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(cache) = serde_json::from_str::<FolderAiCache>(&text)
        && cache.version == AI_CACHE_VERSION
    {
        return cache;
    }
    FolderAiCache {
        version: AI_CACHE_VERSION,
        folder: folder.to_string_lossy().to_string(),
        ..Default::default()
    }
}

pub fn save_folder_ai_cache(
    paths: &AppPaths,
    folder: &Path,
    cache: &FolderAiCache,
) -> std::io::Result<()> {
    save_folder_ai_cache_with_mode(paths, folder, cache, false)
}

pub fn save_folder_ai_cache_with_mode(
    paths: &AppPaths,
    folder: &Path,
    cache: &FolderAiCache,
    store_in_working_folder: bool,
) -> std::io::Result<()> {
    if store_in_working_folder {
        let local_file = working_folder_ai_cache_file(folder);
        if cache.features.is_empty() && cache.last_grouping.is_none() {
            if local_file.exists() {
                fs::remove_file(&local_file)?;
            }
            return Ok(());
        }
        let json = serde_json::to_string(cache)?;
        return fs::write(local_file, json);
    }
    fs::create_dir_all(&paths.sessions_dir)?;
    let json = serde_json::to_string(cache)?;
    fs::write(paths.ai_cache_file_for(folder), json)
}

pub const WORKING_FOLDER_CULLING_FILE: &str = ".rawsuite-pick.json";

/// Path to the per-folder culling data file stored directly in the working folder.
pub fn working_folder_session_file(folder: &Path) -> PathBuf {
    folder.join(WORKING_FOLDER_CULLING_FILE)
}

pub fn load_folder_session(paths: &AppPaths, folder: &Path) -> FolderSession {
    load_folder_session_with_mode(paths, folder, false)
}

pub fn load_folder_session_with_mode(
    paths: &AppPaths,
    folder: &Path,
    store_in_working_folder: bool,
) -> FolderSession {
    if store_in_working_folder {
        let local_file = working_folder_session_file(folder);
        if let Ok(text) = fs::read_to_string(&local_file)
            && let Ok(session) = serde_json::from_str::<FolderSession>(&text)
        {
            return session;
        }
    }
    let file = paths.session_file_for(folder);
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(session) = serde_json::from_str::<FolderSession>(&text)
    {
        return session;
    }
    FolderSession {
        folder: folder.to_string_lossy().to_string(),
        ..Default::default()
    }
}

pub fn save_folder_session(
    paths: &AppPaths,
    folder: &Path,
    entries: &[ImageEntry],
    trash_history: &[TrashLogEntry],
    auto_advance: bool,
    last_selected_file: Option<String>,
) -> std::io::Result<()> {
    save_folder_session_with_mode(
        paths,
        folder,
        entries,
        trash_history,
        auto_advance,
        last_selected_file,
        false,
    )
}

pub fn save_folder_session_with_mode(
    paths: &AppPaths,
    folder: &Path,
    entries: &[ImageEntry],
    trash_history: &[TrashLogEntry],
    auto_advance: bool,
    last_selected_file: Option<String>,
    store_in_working_folder: bool,
) -> std::io::Result<()> {
    let mut items = HashMap::new();
    for entry in entries {
        if entry.flag != CullFlag::Unmarked || entry.rating > 0 {
            items.insert(
                entry.file_name.clone(),
                SavedItemState {
                    flag: entry.flag,
                    rating: entry.rating,
                },
            );
        }
    }

    if store_in_working_folder {
        let local_file = working_folder_session_file(folder);
        if items.is_empty() && trash_history.is_empty() {
            if local_file.exists() {
                fs::remove_file(&local_file)?;
            }
            return Ok(());
        }
        let session = FolderSession {
            folder: folder.to_string_lossy().to_string(),
            items,
            trash_history: trash_history.to_vec(),
            auto_advance,
            last_selected_file,
        };
        let json = serde_json::to_string_pretty(&session)?;
        return fs::write(local_file, json);
    }

    fs::create_dir_all(&paths.sessions_dir)?;
    let session = FolderSession {
        folder: folder.to_string_lossy().to_string(),
        items,
        trash_history: trash_history.to_vec(),
        auto_advance,
        last_selected_file,
    };

    let json = serde_json::to_string_pretty(&session)?;
    fs::write(paths.session_file_for(folder), json)
}

/// Applies previously saved flags/stars onto freshly scanned entries.
pub fn apply_session_to_entries(session: &FolderSession, entries: &mut [ImageEntry]) {
    for entry in entries.iter_mut() {
        if let Some(saved) = session.items.get(&entry.file_name) {
            entry.flag = saved.flag;
            entry.rating = saved.rating.min(5);
        }
    }
}

/// Writes Lightroom/Darktable-compatible `.xmp` sidecars next to flagged/rated images.
pub fn export_xmp_sidecars(entries: &[ImageEntry]) -> Result<usize, String> {
    let mut written = 0usize;
    for entry in entries {
        if entry.flag == CullFlag::Unmarked && entry.rating == 0 {
            continue;
        }
        let xmp_path = entry.path.with_extension("xmp");
        let label = match entry.flag {
            CullFlag::Picked => "Green",
            CullFlag::Rejected => "Red",
            CullFlag::Unmarked => "",
        };
        let pick_val = match entry.flag {
            CullFlag::Picked => 1,
            CullFlag::Rejected => -1,
            CullFlag::Unmarked => 0,
        };
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmp:Rating="{rating}"
    xmp:Label="{label}"
    lr:pick="{pick_val}"/>
 </rdf:RDF>
</x:xmpmeta>
"#,
            rating = entry.rating,
            label = label,
            pick_val = pick_val
        );
        fs::write(&xmp_path, xml)
            .map_err(|e| format!("Failed writing {}: {e}", xmp_path.display()))?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_profile_defaults_and_backward_compat_deserialization() {
        let def = UserProfile::default();
        assert!(def.maximized);
        assert!(def.show_focus_point);
        assert!(!def.subject_tracking_zoom);
        assert!(!def.swipe_navigation_enabled);
        assert_eq!(
            def.thumb_double_click_app,
            ThumbDoubleClickTarget::RawSuiteDevelop
        );
        assert!(def.lightroom_path.is_none());
        assert!(def.rawsuite_starstacker_path.is_none());
        assert_eq!(def.inspector_width, 275.0);
        assert_eq!(def.filmstrip_height, 116.0);

        // Older partial profile JSON missing newer fields must deserialize with defaults.
        let legacy = r#"{"maximized": false, "window_size": [1280.0, 720.0]}"#;
        let parsed: UserProfile = serde_json::from_str(legacy).expect("legacy profile parse");
        assert!(!parsed.maximized);
        assert_eq!(parsed.window_size, [1280.0, 720.0]);
        assert!(parsed.show_focus_point);
        assert!(!parsed.subject_tracking_zoom);
        assert!(!parsed.swipe_navigation_enabled);
        assert_eq!(
            parsed.thumb_double_click_app,
            ThumbDoubleClickTarget::RawSuiteDevelop
        );
        assert!(parsed.rawsuite_starstacker_path.is_none());
        assert!(parsed.section_open_states.is_empty());
        assert_eq!(parsed.inspector_width, 275.0);
        assert_eq!(parsed.filmstrip_height, 116.0);

        let mut custom = UserProfile {
            subject_tracking_zoom: true,
            swipe_navigation_enabled: true,
            thumb_double_click_app: ThumbDoubleClickTarget::Lightroom,
            lightroom_path: Some(PathBuf::from("C:/Program Files/Adobe/Lightroom.exe")),
            rawsuite_starstacker_path: Some(PathBuf::from(
                "C:/Program Files/RawSuiteStarStacker/rawsuite-starstacker.exe",
            )),
            ..Default::default()
        };
        custom
            .section_open_states
            .insert("cull_trash".to_string(), false);
        custom
            .section_open_states
            .insert("batch_tools".to_string(), true);
        let json = serde_json::to_string(&custom).expect("serialize profile");
        let roundtrip: UserProfile = serde_json::from_str(&json).expect("roundtrip profile");
        assert!(roundtrip.subject_tracking_zoom);
        assert!(roundtrip.swipe_navigation_enabled);
        assert_eq!(
            roundtrip.thumb_double_click_app,
            ThumbDoubleClickTarget::Lightroom
        );
        assert_eq!(roundtrip.lightroom_path, custom.lightroom_path);
        assert_eq!(
            roundtrip.rawsuite_starstacker_path,
            custom.rawsuite_starstacker_path
        );
        assert_eq!(
            roundtrip.section_open_states.get("cull_trash"),
            Some(&false)
        );
        assert_eq!(
            roundtrip.section_open_states.get("batch_tools"),
            Some(&true)
        );
        assert!(roundtrip.last_opened_files.is_empty());

        let with_files = UserProfile {
            last_opened_folders: vec![PathBuf::from("C:/photos")],
            last_opened_files: vec![Some("DSC00706.ARW".to_string())],
            ..UserProfile::default()
        };
        let encoded_files = serde_json::to_string(&with_files).unwrap();
        let decoded_files: UserProfile = serde_json::from_str(&encoded_files).unwrap();
        assert_eq!(
            decoded_files.last_opened_files,
            vec![Some("DSC00706.ARW".to_string())]
        );
    }

    #[test]
    fn autodetect_rawsuite_develop_finds_sibling_release_if_present() {
        let bin = if cfg!(windows) {
            "rawsuite-develop.exe"
        } else {
            "rawsuite-develop"
        };
        let sibling = Path::new("../rawsuite-develop/target/release").join(bin);
        if sibling.is_file() {
            let detected = autodetect_rawsuite_develop_path();
            assert!(
                detected.is_some(),
                "expected RawSuite: Develop to be auto-detected"
            );
            assert!(detected.unwrap().is_file());
        }
    }

    #[test]
    fn autodetect_rawsuite_starstacker_finds_sibling_release_if_present() {
        let bin = if cfg!(windows) {
            "rawsuite-starstacker.exe"
        } else {
            "rawsuite-starstacker"
        };
        let sibling = Path::new("../rawsuite-starstacker/target/release").join(bin);
        if sibling.is_file() {
            let detected = autodetect_rawsuite_starstacker_path();
            assert!(
                detected.is_some(),
                "expected RawSuite - StarStacker to be auto-detected"
            );
            assert!(detected.unwrap().is_file());
        }
    }

    #[test]
    fn autodetect_gimp_path_returns_existing_file_when_present() {
        if let Some(path) = autodetect_gimp_path() {
            assert!(path.is_file(), "detected GIMP path should exist: {}", path.display());
        }
    }

    #[test]
    fn folder_session_defaults_auto_advance_to_true() {
        let def = FolderSession::default();
        assert!(def.auto_advance);

        let partial = r#"{"folder":"C:/photos","items":{}}"#;
        let parsed: FolderSession = serde_json::from_str(partial).expect("parse partial session");
        assert!(parsed.auto_advance);

        let paths = AppPaths {
            sessions_dir: std::env::temp_dir()
                .join(format!("rawsuite_pick_sess_def_{}", std::process::id())),
            thumb_cache_dir: std::env::temp_dir(),
        };
        let loaded = load_folder_session(&paths, Path::new("Z:/nonexistent_folder_xyz"));
        assert!(loaded.auto_advance);
    }

    #[test]
    fn fullscreen_panels_roundtrip_and_legacy_defaults() {
        let legacy: UserProfile = serde_json::from_str("{}").expect("empty profile");
        assert_eq!(legacy.fullscreen_panels, FullscreenPanelsState::default());
        assert!(!legacy.fullscreen_panels.inspector.open);
        assert!(
            (legacy.fullscreen_panel_opacity - DEFAULT_FULLSCREEN_PANEL_OPACITY).abs() < 1e-6
        );

        let mut profile = UserProfile::default();
        profile.fullscreen_panels.folders = FullscreenPanelGeometry {
            open: true,
            collapsed: true,
            pos: Some([24.0, 96.0]),
            size: Some([310.0, 480.0]),
        };
        profile.fullscreen_panels.inspector.open = true;
        profile.fullscreen_panel_opacity = 0.65;
        let json = serde_json::to_string(&profile).expect("serialize");
        let restored: UserProfile = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.fullscreen_panels, profile.fullscreen_panels);
        assert!((restored.fullscreen_panel_opacity - 0.65).abs() < 1e-6);
    }

    #[test]
    fn working_folder_culling_data_skips_and_deletes_when_empty_and_respects_config() {
        let base = std::env::temp_dir().join(format!(
            "rawsuite_pick_wf_cull_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let work_dir = base.join("photos");
        let sessions_dir = base.join("sessions");
        fs::create_dir_all(&work_dir).unwrap();
        let paths = AppPaths {
            sessions_dir,
            thumb_cache_dir: base.join("thumbs"),
        };

        let mut entry = ImageEntry {
            id: 1,
            path: work_dir.join("IMG_0001.ARW"),
            file_name: "IMG_0001.ARW".to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size: 1024,
            modified_epoch_secs: 0,
            exif: Default::default(),
            exif_loaded: false,
            flag: CullFlag::Unmarked,
            rating: 0,
        };

        // 1. Default profile has store_culling_data_in_working_folder = true
        let legacy: UserProfile = serde_json::from_str("{}").expect("empty profile");
        assert!(legacy.store_culling_data_in_working_folder);

        // 2. No culling data -> file must not be created even if last_selected_file is Some
        save_folder_session_with_mode(
            &paths,
            &work_dir,
            std::slice::from_ref(&entry),
            &[],
            true,
            Some("IMG_0001.ARW".to_string()),
            true,
        )
        .unwrap();
        let local_file = working_folder_session_file(&work_dir);
        assert!(!local_file.exists());

        // 3. Flagged item -> creates .rawsuite-pick.json in working folder and loads it back
        entry.flag = CullFlag::Picked;
        entry.rating = 4;
        save_folder_session_with_mode(
            &paths,
            &work_dir,
            std::slice::from_ref(&entry),
            &[],
            true,
            Some("IMG_0001.ARW".to_string()),
            true,
        )
        .unwrap();
        assert!(local_file.is_file());
        let loaded = load_folder_session_with_mode(&paths, &work_dir, true);
        assert_eq!(loaded.items.get("IMG_0001.ARW").unwrap().flag, CullFlag::Picked);
        assert_eq!(loaded.items.get("IMG_0001.ARW").unwrap().rating, 4);

        // 4. Clearing flags/ratings -> deletes .rawsuite-pick.json
        entry.flag = CullFlag::Unmarked;
        entry.rating = 0;
        save_folder_session_with_mode(
            &paths,
            &work_dir,
            std::slice::from_ref(&entry),
            &[],
            true,
            Some("IMG_0001.ARW".to_string()),
            true,
        )
        .unwrap();
        assert!(!local_file.exists());

        // 5. Turned off -> stores in sessions_dir like before, not in working folder
        entry.flag = CullFlag::Rejected;
        save_folder_session_with_mode(
            &paths,
            &work_dir,
            std::slice::from_ref(&entry),
            &[],
            true,
            None,
            false,
        )
        .unwrap();
        assert!(!local_file.exists());
        assert!(paths.session_file_for(&work_dir).is_file());

        // 6. AI cache persists in working folder when store_in_working_folder = true
        let mut ai_cache = FolderAiCache {
            version: AI_CACHE_VERSION,
            folder: work_dir.to_string_lossy().to_string(),
            ..Default::default()
        };
        ai_cache.last_grouping = Some(GroupingResult {
            total_analyzed: 5,
            grouped_images: 2,
            ..Default::default()
        });
        save_folder_ai_cache_with_mode(&paths, &work_dir, &ai_cache, true).unwrap();
        let local_ai = working_folder_ai_cache_file(&work_dir);
        assert!(local_ai.is_file());
        let loaded_ai = load_folder_ai_cache_with_mode(&paths, &work_dir, true);
        assert_eq!(loaded_ai.last_grouping.unwrap().total_analyzed, 5);

        let _ = fs::remove_dir_all(&base);
    }
}
