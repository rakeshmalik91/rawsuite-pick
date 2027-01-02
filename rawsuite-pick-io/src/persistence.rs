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

fn default_grid_card_width() -> f32 {
    210.0
}

fn default_grouping_burst_gap_ms() -> i64 {
    4000
}

fn default_grouping_pick_count() -> usize {
    1
}

fn default_cache_max_age_days() -> u32 {
    30
}

fn default_cache_max_size_mb() -> u32 {
    2048
}

fn default_grouping_custom_thresh() -> f32 {
    0.90
}

/// Maximum number of destination folders kept in the "Recent folders" list
/// of the thumbnail **Move/Copy selected to folder** menus (each action has
/// its own most-recent-first list).
pub const MAX_RECENT_FOLDERS: usize = 5;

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

/// Controls how RAW files are decoded by default while navigating (fit view).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RawViewMode {
    /// Fast embedded quick-look JPEG (e.g. Sony 1616x1080 IFD0 preview).
    #[default]
    #[serde(alias = "Auto", alias = "EmbeddedFullRes", alias = "Raw75", alias = "Raw100", alias = "Raw100Gpu")]
    QuickLook,
    /// 25% fast preview (FastThumb with rawler fallback).
    Raw25,
    /// 50% preview (JpgFromRaw scaled to 50% with rawler fallback).
    Raw50,
}

impl RawViewMode {
    pub const ALL: &'static [Self] = &[Self::QuickLook, Self::Raw25, Self::Raw50];

    pub fn label(self) -> &'static str {
        match self {
            Self::QuickLook => "Quick Look",
            Self::Raw25 => "RAW 25%",
            Self::Raw50 => "RAW 50%",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::QuickLook => "Quick",
            Self::Raw25 => "RAW 25%",
            Self::Raw50 => "RAW 50%",
        }
    }

    pub fn is_raw(self) -> bool {
        !matches!(self, Self::QuickLook)
    }

    pub fn scale_pct(self) -> u8 {
        match self {
            Self::QuickLook => 0,
            Self::Raw25 => 25,
            Self::Raw50 => 50,
        }
    }
}

/// Controls how RAW files are decoded when zoomed in (`>= 115%`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RawZoomMode {
    /// Full-resolution embedded camera JPEG (`JpgFromRaw`).
    #[default]
    EmbeddedFullRes,
    /// 100% GPU-accelerated Bayer RAW demosaic (with CPU `rawler` fallback).
    Raw100Gpu,
    /// Keep using the navigating view mode when zoomed in.
    Disabled,
}

impl RawZoomMode {
    pub const ALL: &'static [Self] = &[Self::EmbeddedFullRes, Self::Raw100Gpu, Self::Disabled];

    pub fn label(self) -> &'static str {
        match self {
            Self::EmbeddedFullRes => "Embedded Full-Res",
            Self::Raw100Gpu => "RAW 100% GPU",
            Self::Disabled => "Disable",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::EmbeddedFullRes => "Zoom: Full JPG",
            Self::Raw100Gpu => "Zoom: RAW 100%",
            Self::Disabled => "Zoom: Off",
        }
    }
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

/// Shape of the floating fullscreen Controls panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FullscreenControlsShape {
    Horizontal,
    #[default]
    Circular,
}

/// Configurable action buttons available in the fullscreen Controls panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FullscreenControlButton {
    FitToggle,
    Loupe,
    Grid,
    Compare,
    MultiCompare,
    Folders,
    Inspector,
    Filmstrip,
    Workspaces,
    Exit,
    Prev,
    Next,
    Pick,
    Unmark,
    Reject,
    OpenInDevelop,
    FullRaw,
    FocusPeaking,
    Clipping,
    Settings,
}

impl FullscreenControlButton {
    pub const DEFAULT: &'static [Self] = &[
        Self::FitToggle,
        Self::Loupe,
        Self::Grid,
        Self::Compare,
        Self::MultiCompare,
        Self::Folders,
        Self::Inspector,
        Self::Filmstrip,
        Self::Workspaces,
        Self::Exit,
    ];

    pub const ALL: &'static [Self] = &[
        Self::FitToggle,
        Self::Loupe,
        Self::Grid,
        Self::Compare,
        Self::MultiCompare,
        Self::Prev,
        Self::Next,
        Self::Pick,
        Self::Unmark,
        Self::Reject,
        Self::OpenInDevelop,
        Self::FullRaw,
        Self::FocusPeaking,
        Self::Clipping,
        Self::Folders,
        Self::Inspector,
        Self::Filmstrip,
        Self::Workspaces,
        Self::Settings,
        Self::Exit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FitToggle => "Fit / 100%",
            Self::Loupe => "Loupe",
            Self::Grid => "Grid",
            Self::Compare => "Compare",
            Self::MultiCompare => "Multi-Compare",
            Self::Folders => "Folders",
            Self::Inspector => "Inspector",
            Self::Filmstrip => "Filmstrip",
            Self::Workspaces => "Workspaces",
            Self::Exit => "Exit Fullscreen",
            Self::Prev => "Previous",
            Self::Next => "Next",
            Self::Pick => "Pick",
            Self::Unmark => "Unmark",
            Self::Reject => "Reject",
            Self::OpenInDevelop => "Open in Develop",
            Self::FullRaw => "Full RAW",
            Self::FocusPeaking => "Focus Peaking",
            Self::Clipping => "Clipping Overlay",
            Self::Settings => "Settings",
        }
    }
}

/// Configuration for the floating fullscreen Controls panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FullscreenControlsConfig {
    #[serde(default)]
    pub shape: FullscreenControlsShape,
    #[serde(default = "default_fullscreen_control_buttons")]
    pub buttons: Vec<FullscreenControlButton>,
}

fn default_fullscreen_control_buttons() -> Vec<FullscreenControlButton> {
    FullscreenControlButton::DEFAULT.to_vec()
}

impl Default for FullscreenControlsConfig {
    fn default() -> Self {
        Self {
            shape: FullscreenControlsShape::default(),
            buttons: default_fullscreen_control_buttons(),
        }
    }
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
    #[serde(default)]
    pub controls_bottom: FullscreenPanelGeometry,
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
    #[serde(default = "default_grid_card_width")]
    pub grid_card_width: f32,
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
    #[serde(default)]
    pub fullscreen_panels_by_screen: BTreeMap<String, FullscreenPanelsState>,
    #[serde(default = "default_fullscreen_panel_opacity")]
    pub fullscreen_panel_opacity: f32,
    #[serde(default = "default_true")]
    pub store_culling_data_in_working_folder: bool,
    #[serde(default = "default_cache_max_age_days")]
    pub cache_max_age_days: u32,
    #[serde(default = "default_cache_max_size_mb")]
    pub cache_max_size_mb: u32,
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
    /// Destination folders picked via **Browse…** in the thumbnail
    /// **Move selected to folder** action, most-recent-first and capped at
    /// [`MAX_RECENT_FOLDERS`]. Only Browse picks are recorded (sibling,
    /// `PICKED`/`REJECTED`, and Recent picks are already listed in the
    /// submenu). Shown (full path) so a browsed folder can be reused
    /// directly next time.
    #[serde(default)]
    pub recent_move_folders: Vec<PathBuf>,
    /// Same Browse-only MRU list for the **Copy selected to folder** action,
    /// kept separate from [`Self::recent_move_folders`] so each submenu's
    /// **Recent folders** lists destinations browsed to by that action.
    #[serde(default)]
    pub recent_copy_folders: Vec<PathBuf>,
    /// Customizable multi-binding keyboard shortcuts (missing entries use defaults).
    #[serde(default)]
    pub shortcuts: crate::keybindings::ShortcutMap,
    /// Layout and visible buttons for the floating fullscreen Controls panel.
    #[serde(default)]
    pub fullscreen_controls: FullscreenControlsConfig,
    /// Persisted RAW viewport decoding mode while navigating (`Quick Look`, `RAW 25%`, `RAW 50%`).
    #[serde(default)]
    pub raw_view_mode: RawViewMode,
    /// Persisted RAW decoding mode when zoomed in (`Embedded Full-Res`, `RAW 100% GPU`, `Disable`).
    #[serde(default)]
    pub raw_zoom_mode: RawZoomMode,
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
            grid_card_width: default_grid_card_width(),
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
            fullscreen_panels_by_screen: BTreeMap::new(),
            fullscreen_panel_opacity: default_fullscreen_panel_opacity(),
            store_culling_data_in_working_folder: true,
            cache_max_age_days: default_cache_max_age_days(),
            cache_max_size_mb: default_cache_max_size_mb(),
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
            recent_move_folders: Vec::new(),
            recent_copy_folders: Vec::new(),
            shortcuts: crate::keybindings::ShortcutMap::default(),
            fullscreen_controls: FullscreenControlsConfig::default(),
            raw_view_mode: RawViewMode::default(),
            raw_zoom_mode: RawZoomMode::default(),
        }
    }
}

/// Searches explicit roots (each root's direct exe, then sibling
/// `target/release` and `target/debug` builds) followed by PATH directories
/// for the repository executable. Split out of `autodetect_rawsuite_app_path`
/// so the search itself can be tested against temporary directories.
fn find_rawsuite_executable(
    repository: &str,
    roots: &[PathBuf],
    path_dirs: &[PathBuf],
) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{repository}.exe")
    } else {
        repository.to_string()
    };

    for root in roots {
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

    for dir in path_dirs {
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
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

    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path_var| std::env::split_paths(&path_var).collect())
        .unwrap_or_default();
    if let Some(found) = find_rawsuite_executable(repository, &roots, &path_dirs) {
        return Some(found);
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

#[cfg(target_os = "windows")]
fn lightroom_windows_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        root.join("Adobe/Adobe Lightroom Classic/Lightroom.exe"),
        root.join("Adobe/Adobe Lightroom/lightroom.exe"),
        root.join("Adobe/Adobe Lightroom CC/lightroom.exe"),
    ]
}

/// Searches standard Adobe Lightroom Classic / Lightroom install locations.
pub fn autodetect_lightroom_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_key) {
                let root = PathBuf::from(base);
                for candidate in lightroom_windows_candidates(&root) {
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

#[cfg(target_os = "windows")]
fn gimp_windows_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        root.join("GIMP 3/bin/gimp-3.exe"),
        root.join("GIMP 3/bin/gimp.exe"),
        root.join("GIMP 2/bin/gimp-2.10.exe"),
        root.join("GIMP 2/bin/gimp-2.12.exe"),
        root.join("Programs/GIMP 3/bin/gimp-3.exe"),
        root.join("Programs/GIMP 2/bin/gimp-2.10.exe"),
        root.join("Microsoft/WindowsApps/gimp-3.exe"),
        root.join("Microsoft/WindowsApps/gimp.exe"),
    ]
}

/// Searches standard GIMP install locations and PATH.
pub fn autodetect_gimp_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_key) {
                let root = PathBuf::from(base);
                for candidate in gimp_windows_candidates(&root) {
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

/// Comparison key for folder paths: canonicalized when the folder exists so
/// different spellings of the same folder (`.`, trailing separator, symlinks,
/// Windows `\\?\` verbatim prefix) compare equal, case-insensitively on
/// Windows. Falls back to the lexical path for folders that no longer exist.
fn folder_path_key(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut key = resolved
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if cfg!(windows) {
        key = key.to_ascii_lowercase();
    }
    key
}

/// `true` when both paths refer to the same folder (see [`folder_path_key`]).
pub fn same_folder_path(a: &Path, b: &Path) -> bool {
    folder_path_key(a) == folder_path_key(b)
}

/// Records `dest_dir` at the front of a recent-folders MRU list
/// (move or copy destinations):
/// any existing entry for the same folder is removed (so reusing a folder
/// promotes it instead of duplicating it) and the list is capped at
/// [`MAX_RECENT_FOLDERS`]. The destination is stored as given (not
/// canonicalized) so the menu can show the path exactly as the user picked it.
pub fn push_recent_folder(recent: &mut Vec<PathBuf>, dest_dir: &Path) {
    recent.retain(|existing| !same_folder_path(existing, dest_dir));
    recent.insert(0, dest_dir.to_path_buf());
    recent.truncate(MAX_RECENT_FOLDERS);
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
        assert_eq!(def.cache_max_age_days, 30);
        assert_eq!(def.cache_max_size_mb, 2048);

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
        assert_eq!(parsed.cache_max_age_days, 30);
        assert_eq!(parsed.cache_max_size_mb, 2048);

        let mut custom = UserProfile {
            subject_tracking_zoom: true,
            swipe_navigation_enabled: true,
            cache_max_age_days: 45,
            cache_max_size_mb: 4096,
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
        assert_eq!(roundtrip.cache_max_age_days, 45);
        assert_eq!(roundtrip.cache_max_size_mb, 4096);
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
    fn recent_folders_mru_order_dedup_cap_and_legacy_default() {
        // Legacy profile without the fields deserializes to empty lists.
        let legacy: UserProfile = serde_json::from_str("{}").expect("empty profile");
        assert!(legacy.recent_move_folders.is_empty());
        assert!(legacy.recent_copy_folders.is_empty());
        assert!(UserProfile::default().recent_move_folders.is_empty());
        assert!(UserProfile::default().recent_copy_folders.is_empty());

        let a = PathBuf::from("D:/photos/shoot-a/PICKED");
        let b = PathBuf::from("D:/photos/shoot-b");
        let c = PathBuf::from("D:/exports/2026");
        let mut recent: Vec<PathBuf> = Vec::new();
        push_recent_folder(&mut recent, &a);
        push_recent_folder(&mut recent, &b);
        push_recent_folder(&mut recent, &c);
        assert_eq!(recent, vec![c.clone(), b.clone(), a.clone()]);

        // Re-moving to an existing entry promotes it to the front, no duplicate.
        push_recent_folder(&mut recent, &a);
        assert_eq!(recent, vec![a.clone(), c.clone(), b.clone()]);

        // The list is capped at MAX_RECENT_FOLDERS, oldest dropped.
        for name in ["d", "e", "f", "g"] {
            push_recent_folder(&mut recent, &PathBuf::from(format!("D:/photos/{name}")));
        }
        assert_eq!(recent.len(), MAX_RECENT_FOLDERS);
        assert_eq!(recent[0], PathBuf::from("D:/photos/g"));
        assert!(
            !recent.contains(&b),
            "oldest entries are evicted: {recent:?}"
        );

        // The same folder spelled differently (trailing separator) dedups.
        push_recent_folder(&mut recent, &PathBuf::from("D:/photos/g/"));
        assert_eq!(recent.len(), MAX_RECENT_FOLDERS);
        assert_eq!(
            recent
                .iter()
                .filter(|p| same_folder_path(p, &PathBuf::from("D:/photos/g")))
                .count(),
            1
        );

        // Round-trips through the profile JSON (move and copy lists are
        // independent: recording a copy destination does not touch move).
        let mut recent_copy: Vec<PathBuf> = Vec::new();
        push_recent_folder(&mut recent_copy, &b);
        let profile = UserProfile {
            recent_move_folders: recent.clone(),
            recent_copy_folders: recent_copy.clone(),
            ..UserProfile::default()
        };
        let json = serde_json::to_string(&profile).unwrap();
        let decoded: UserProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.recent_move_folders, recent);
        assert_eq!(decoded.recent_copy_folders, recent_copy);
    }

    #[test]
    fn same_folder_path_matches_equivalent_spellings() {
        let dir = unique_persistence_dir("same_folder");
        let folder = dir.join("sub");
        fs::create_dir_all(&folder).unwrap();

        assert!(same_folder_path(&folder, &folder));
        assert!(same_folder_path(&folder, &dir.join("sub/")));
        assert!(same_folder_path(&folder, &dir.join("./sub")));
        assert!(!same_folder_path(&folder, &dir));
        #[cfg(windows)]
        {
            let lowered = folder.to_string_lossy().to_ascii_lowercase();
            assert!(same_folder_path(&folder, Path::new(&lowered)));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    fn exe_name_for(repository: &str) -> String {
        if cfg!(windows) {
            format!("{repository}.exe")
        } else {
            repository.to_string()
        }
    }

    fn unique_persistence_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_persist_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn find_rawsuite_executable_checks_direct_release_debug_then_path() {
        let base = unique_persistence_dir("find_exe");
        let exe = exe_name_for("rawsuite-develop");

        // Nothing exists anywhere yet.
        assert_eq!(
            find_rawsuite_executable("rawsuite-develop", std::slice::from_ref(&base), &[]),
            None
        );

        // Debug build only -> found as the debug candidate.
        let debug_exe = base
            .join("rawsuite-develop/target/debug")
            .join(&exe);
        fs::create_dir_all(debug_exe.parent().unwrap()).unwrap();
        fs::write(&debug_exe, b"").unwrap();
        assert_eq!(
            find_rawsuite_executable("rawsuite-develop", std::slice::from_ref(&base), &[]),
            Some(debug_exe.clone())
        );

        // Release build appears -> preferred over debug within the same root.
        let release_exe = base
            .join("rawsuite-develop/target/release")
            .join(&exe);
        fs::create_dir_all(release_exe.parent().unwrap()).unwrap();
        fs::write(&release_exe, b"").unwrap();
        assert_eq!(
            find_rawsuite_executable("rawsuite-develop", std::slice::from_ref(&base), &[]),
            Some(release_exe)
        );

        // A direct exe beside the root beats the sibling target builds.
        // On Windows `rawsuite-develop.exe` and `rawsuite-develop/` can share `base`;
        // on Unix they share the same path name, so place the direct exe in an earlier root.
        let (direct_roots, direct_exe, direct_cleanup) = if cfg!(windows) {
            (vec![base.clone()], base.join(&exe), None)
        } else {
            let dir = unique_persistence_dir("find_exe_direct");
            let p = dir.join(&exe);
            (vec![dir.clone(), base.clone()], p, Some(dir))
        };
        fs::write(&direct_exe, b"").unwrap();
        assert_eq!(
            find_rawsuite_executable("rawsuite-develop", &direct_roots, &[]),
            Some(direct_exe)
        );
        if let Some(dir) = direct_cleanup {
            let _ = fs::remove_dir_all(dir);
        }

        // PATH directories are only consulted after all roots miss.
        let path_dir = unique_persistence_dir("find_exe_path");
        let path_exe = path_dir.join(&exe);
        fs::write(&path_exe, b"").unwrap();
        let empty_root = unique_persistence_dir("find_exe_empty");
        assert_eq!(
            find_rawsuite_executable(
                "rawsuite-develop",
                std::slice::from_ref(&empty_root),
                std::slice::from_ref(&path_dir),
            ),
            Some(path_exe)
        );

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&path_dir);
        let _ = fs::remove_dir_all(&empty_root);
    }

    #[test]
    fn find_rawsuite_executable_respects_root_order() {
        let first = unique_persistence_dir("find_order_first");
        let second = unique_persistence_dir("find_order_second");
        let exe = exe_name_for("rawsuite-starstacker");
        fs::write(first.join(&exe), b"").unwrap();
        fs::write(second.join(&exe), b"").unwrap();

        assert_eq!(
            find_rawsuite_executable(
                "rawsuite-starstacker",
                &[first.clone(), second.clone()],
                &[]
            ),
            Some(first.join(&exe))
        );
        assert_eq!(
            find_rawsuite_executable("rawsuite-starstacker", &[second.clone(), first.clone()], &[]),
            Some(second.join(&exe))
        );

        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    #[test]
    fn autodetect_results_point_at_existing_files_when_found() {
        // Machine-dependent smoke invariant: detection may legitimately find
        // nothing on a bare CI runner, but anything it returns must exist.
        if let Some(path) = autodetect_rawsuite_develop_path() {
            assert!(path.is_file(), "detected path must exist: {}", path.display());
            assert!(path
                .file_name()
                .is_some_and(|n| n.to_string_lossy() == exe_name_for("rawsuite-develop")));
        }
        if let Some(path) = autodetect_rawsuite_starstacker_path() {
            assert!(path.is_file(), "detected path must exist: {}", path.display());
        }
        if let Some(path) = autodetect_gimp_path() {
            assert!(path.is_file(), "detected GIMP path should exist: {}", path.display());
        }
        if let Some(path) = autodetect_lightroom_path() {
            assert!(path.is_file(), "detected Lightroom path should exist: {}", path.display());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_editor_candidate_lists_cover_all_install_roots() {
        let root = Path::new("C:/Program Files");
        let gimp = gimp_windows_candidates(root);
        assert_eq!(gimp.len(), 8);
        assert_eq!(gimp[0], root.join("GIMP 3/bin/gimp-3.exe"));
        assert_eq!(gimp[7], root.join("Microsoft/WindowsApps/gimp.exe"));
        assert!(gimp.iter().all(|p| p.extension().is_some_and(|e| e == "exe")));

        let lightroom = lightroom_windows_candidates(root);
        assert_eq!(lightroom.len(), 3);
        assert_eq!(
            lightroom[0],
            root.join("Adobe/Adobe Lightroom Classic/Lightroom.exe")
        );
        assert_eq!(lightroom[2], root.join("Adobe/Adobe Lightroom CC/lightroom.exe"));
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
    fn fullscreen_bottom_controls_roundtrip() {
        let mut profile = UserProfile::default();
        profile.fullscreen_panels.controls_bottom.pos = Some([120.0, 700.0]);
        profile.fullscreen_panels.controls_bottom.size = Some([900.0, 74.0]);
        let json = serde_json::to_string(&profile).expect("serialize");
        let restored: UserProfile = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(
            restored.fullscreen_panels.controls_bottom,
            profile.fullscreen_panels.controls_bottom
        );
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

    fn persistence_entry(dir: &Path, name: &str, flag: CullFlag, rating: u8) -> ImageEntry {
        ImageEntry {
            id: 0,
            path: dir.join(name),
            file_name: name.to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size: 10,
            modified_epoch_secs: 0,
            exif: Default::default(),
            exif_loaded: false,
            flag,
            rating,
        }
    }

    #[test]
    fn folder_session_empty_json_uses_all_defaults() {
        let parsed: FolderSession = serde_json::from_str("{}").expect("empty session JSON");
        assert!(parsed.folder.is_empty());
        assert!(parsed.items.is_empty());
        assert!(parsed.trash_history.is_empty());
        assert!(parsed.auto_advance, "auto_advance must default to true");
        assert_eq!(parsed.last_selected_file, None);
    }

    #[test]
    fn apply_session_to_entries_applies_flags_and_clamps_rating() {
        let mut session = FolderSession::default();
        session.items.insert(
            "picked.arw".to_string(),
            SavedItemState {
                flag: CullFlag::Picked,
                rating: 9, // out-of-range legacy value must clamp to 5 stars
            },
        );
        session.items.insert(
            "rejected.arw".to_string(),
            SavedItemState {
                flag: CullFlag::Rejected,
                rating: 0,
            },
        );

        let dir = Path::new("D:/photos");
        let mut entries = vec![
            persistence_entry(dir, "picked.arw", CullFlag::Unmarked, 0),
            persistence_entry(dir, "rejected.arw", CullFlag::Unmarked, 4),
            persistence_entry(dir, "untouched.arw", CullFlag::Unmarked, 2),
        ];
        apply_session_to_entries(&session, &mut entries);

        assert_eq!(entries[0].flag, CullFlag::Picked);
        assert_eq!(entries[0].rating, 5, "rating 9 must clamp to the 5-star max");
        assert_eq!(entries[1].flag, CullFlag::Rejected);
        assert_eq!(entries[1].rating, 0);
        // Entries absent from the session keep their scanned state.
        assert_eq!(entries[2].flag, CullFlag::Unmarked);
        assert_eq!(entries[2].rating, 2);

        // An empty session changes nothing.
        let mut plain = vec![persistence_entry(dir, "x.arw", CullFlag::Unmarked, 1)];
        apply_session_to_entries(&FolderSession::default(), &mut plain);
        assert_eq!(plain[0].rating, 1);
    }

    #[test]
    fn export_xmp_sidecars_writes_only_marked_entries_with_expected_values() {
        let dir = unique_persistence_dir("xmp_export");
        let entries = vec![
            persistence_entry(&dir, "picked.arw", CullFlag::Picked, 3),
            persistence_entry(&dir, "rejected.arw", CullFlag::Rejected, 0),
            persistence_entry(&dir, "rated.arw", CullFlag::Unmarked, 2),
            persistence_entry(&dir, "plain.arw", CullFlag::Unmarked, 0),
        ];
        for entry in &entries {
            fs::write(&entry.path, b"img").unwrap();
        }

        let written = export_xmp_sidecars(&entries).expect("xmp export");
        assert_eq!(written, 3, "unmarked + unrated entries are skipped");

        let picked_xmp = fs::read_to_string(dir.join("picked.xmp")).unwrap();
        assert!(picked_xmp.contains("xmp:Rating=\"3\""), "{picked_xmp}");
        assert!(picked_xmp.contains("xmp:Label=\"Green\""), "{picked_xmp}");
        assert!(picked_xmp.contains("lr:pick=\"1\""), "{picked_xmp}");

        let rejected_xmp = fs::read_to_string(dir.join("rejected.xmp")).unwrap();
        assert!(rejected_xmp.contains("xmp:Rating=\"0\""), "{rejected_xmp}");
        assert!(rejected_xmp.contains("xmp:Label=\"Red\""), "{rejected_xmp}");
        assert!(rejected_xmp.contains("lr:pick=\"-1\""), "{rejected_xmp}");

        let rated_xmp = fs::read_to_string(dir.join("rated.xmp")).unwrap();
        assert!(rated_xmp.contains("xmp:Rating=\"2\""), "{rated_xmp}");
        assert!(rated_xmp.contains("xmp:Label=\"\""), "{rated_xmp}");
        assert!(rated_xmp.contains("lr:pick=\"0\""), "{rated_xmp}");

        assert!(!dir.join("plain.xmp").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ai_cache_load_rejects_stale_version_and_corrupt_json() {
        let base = unique_persistence_dir("ai_cache_gate");
        let paths = AppPaths {
            sessions_dir: base.join("sessions"),
            thumb_cache_dir: base.join("thumbs"),
        };
        let folder = base.join("photos");
        fs::create_dir_all(&folder).unwrap();
        let cache_file = paths.ai_cache_file_for(&folder);

        // Stale-version cache (with data) falls back to a fresh current cache.
        fs::create_dir_all(cache_file.parent().unwrap()).unwrap();
        let mut stale = FolderAiCache {
            version: AI_CACHE_VERSION - 1,
            folder: folder.to_string_lossy().to_string(),
            features: HashMap::new(),
            last_grouping: None,
        };
        stale.features.insert(
            "fp1".to_string(),
            AiImageFeatures {
                fingerprint: "fp1".to_string(),
                dhash: 7,
                embedding: vec![1.0],
                subjects: Vec::new(),
                eye_heads: Vec::new(),
                breakdown: SharpnessBreakdown {
                    eye_head_sharpness: None,
                    subject_sharpness: None,
                    af_point_sharpness: None,
                    global_sharpness: 10.0,
                    highlight_clip_pct: 0.0,
                    af_inside_subject: false,
                    priority: rawsuite_pick_core::SharpnessPriority::GlobalOnly,
                    composite_score: 10.0,
                },
            },
        );
        fs::write(&cache_file, serde_json::to_string(&stale).unwrap()).unwrap();
        let loaded = load_folder_ai_cache(&paths, &folder);
        assert_eq!(loaded.version, AI_CACHE_VERSION);
        assert!(loaded.features.is_empty(), "stale cache data must be discarded");
        assert_eq!(loaded.folder, folder.to_string_lossy());

        // Corrupt JSON also falls back to a fresh default cache.
        fs::write(&cache_file, "{ not json !!").unwrap();
        let loaded = load_folder_ai_cache(&paths, &folder);
        assert_eq!(loaded.version, AI_CACHE_VERSION);
        assert!(loaded.features.is_empty());

        // Current-version cache round-trips through the sessions directory.
        let fresh = FolderAiCache {
            version: AI_CACHE_VERSION,
            folder: folder.to_string_lossy().to_string(),
            features: HashMap::new(),
            last_grouping: Some(GroupingResult {
                total_analyzed: 9,
                grouped_images: 4,
                ..Default::default()
            }),
        };
        save_folder_ai_cache(&paths, &folder, &fresh).unwrap();
        let loaded = load_folder_ai_cache(&paths, &folder);
        assert_eq!(loaded.last_grouping.unwrap().total_analyzed, 9);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn session_and_ai_cache_file_names_are_deterministic_and_distinct() {
        let paths = AppPaths {
            sessions_dir: PathBuf::from("C:/sessions"),
            thumb_cache_dir: PathBuf::from("C:/thumbs"),
        };
        let folder_a = Path::new("C:/photos/shoot-a");
        let folder_b = Path::new("C:/photos/shoot-b");

        let session_a = paths.session_file_for(folder_a);
        let session_a_again = paths.session_file_for(folder_a);
        let session_b = paths.session_file_for(folder_b);
        let ai_a = paths.ai_cache_file_for(folder_a);

        assert_eq!(session_a, session_a_again, "same folder -> same session file");
        assert_ne!(session_a, session_b, "different folders -> different files");
        assert_ne!(session_a, ai_a, "session and AI cache must not collide");
        assert_eq!(session_a.parent(), Some(Path::new("C:/sessions")));
        assert!(session_a.to_string_lossy().ends_with(".json"));
        assert!(ai_a.to_string_lossy().ends_with(".ai.json"));

        // The hashed stem is a 64-char blake3 hex digest.
        let stem = session_a.file_stem().unwrap().to_string_lossy();
        assert_eq!(stem.len(), 64);
        assert!(stem.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn session_roundtrip_in_sessions_dir_preserves_trash_and_selection() {
        let base = unique_persistence_dir("session_roundtrip");
        let work_dir = base.join("photos");
        fs::create_dir_all(&work_dir).unwrap();
        let paths = AppPaths {
            sessions_dir: base.join("sessions"),
            thumb_cache_dir: base.join("thumbs"),
        };

        let entries = vec![
            persistence_entry(&work_dir, "keep.arw", CullFlag::Picked, 4),
            persistence_entry(&work_dir, "plain.arw", CullFlag::Unmarked, 0),
        ];
        let trash = vec![TrashLogEntry {
            timestamp_utc_secs: 1_700_000_000,
            reason: "test batch".to_string(),
            moved_count: 2,
            failed_count: 1,
            sample_names: vec!["gone1.arw".to_string(), "gone2.arw".to_string()],
        }];
        save_folder_session(
            &paths,
            &work_dir,
            &entries,
            &trash,
            false,
            Some("keep.arw".to_string()),
        )
        .unwrap();

        let loaded = load_folder_session(&paths, &work_dir);
        assert_eq!(loaded.folder, work_dir.to_string_lossy());
        assert!(!loaded.auto_advance);
        assert_eq!(loaded.last_selected_file.as_deref(), Some("keep.arw"));
        // Only the flagged entry is persisted; the plain one is omitted.
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items["keep.arw"].flag, CullFlag::Picked);
        assert_eq!(loaded.items["keep.arw"].rating, 4);
        assert_eq!(loaded.trash_history.len(), 1);
        assert_eq!(loaded.trash_history[0].reason, "test batch");
        assert_eq!(loaded.trash_history[0].moved_count, 2);
        assert_eq!(loaded.trash_history[0].failed_count, 1);
        assert_eq!(loaded.trash_history[0].sample_names.len(), 2);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn user_profile_empty_json_defaults_cover_grouping_and_editor_fields() {
        let profile: UserProfile = serde_json::from_str("{}").expect("empty profile");
        assert_eq!(profile.window_size, [1440.0, 920.0]);
        assert!(profile.maximized);
        assert!(profile.show_tab_bar && profile.show_inspector && profile.show_filmstrip);
        assert_eq!(profile.folder_tree_width, 220.0);
        assert_eq!(profile.inspector_width, 275.0);
        assert_eq!(profile.view_mode, ViewMode::Loupe);
        assert_eq!(profile.sort_mode, SortMode::FileName);
        assert_eq!(
            profile.grouping_mode,
            GroupingMode::BurstAndVisualSimilarity
        );
        assert_eq!(profile.grouping_burst_gap_ms, 4000);
        assert!(profile.grouping_pick_sharpest);
        assert_eq!(profile.grouping_pick_count, 1);
        assert_eq!(profile.grouping_sensitivity, SimilaritySensitivity::Balanced);
        assert!((profile.grouping_custom_thresh - 0.90).abs() < 1e-6);
        assert!(profile.grouping_include_ungrouped);
        assert!(profile.auto_check_updates);
        assert_eq!(profile.last_update_check_unix, 0);
        assert_eq!(profile.associated_extensions, None);
        assert_eq!(profile.export_settings, crate::export::ExportSettings::default());
        // And the fully-defaulted profile equals Default::default().
        assert_eq!(profile, UserProfile::default());
    }
}
