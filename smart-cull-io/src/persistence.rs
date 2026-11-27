//! Non-destructive session persistence (flags, star ratings, preferences, and trash history)
//! stored in OS-standard local app data, plus optional XMP sidecar export.

use smart_cull_core::model::{CullFlag, ImageEntry, TrashLogEntry, ViewMode};
use directories::{BaseDirs, ProjectDirs};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThumbDoubleClickTarget {
    #[default]
    BrightRoom,
    Lightroom,
    LoupeView,
}

/// Global user profile stored in the user's home directory (`~/.smart-cull/profile.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserProfile {
    #[serde(default = "default_window_size")]
    pub window_size: [f32; 2],
    #[serde(default)]
    pub window_pos: Option<[f32; 2]>,
    #[serde(default = "default_true")]
    pub maximized: bool,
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
    pub last_opened_folders: Vec<PathBuf>,
    #[serde(default)]
    pub active_folder_index: usize,
    #[serde(default)]
    pub brightroom_path: Option<PathBuf>,
    #[serde(default)]
    pub lightroom_path: Option<PathBuf>,
    #[serde(default)]
    pub subject_tracking_zoom: bool,
    #[serde(default)]
    pub thumb_double_click_app: ThumbDoubleClickTarget,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            window_size: default_window_size(),
            window_pos: None,
            maximized: true,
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
            last_opened_folders: Vec::new(),
            active_folder_index: 0,
            brightroom_path: None,
            lightroom_path: None,
            subject_tracking_zoom: false,
            thumb_double_click_app: ThumbDoubleClickTarget::BrightRoom,
        }
    }
}

/// Searches sibling project folders, executable directory, PATH, and standard install locations
/// to auto-detect the BrightRoom RAW editor binary (`brightroom-app`).
pub fn autodetect_brightroom_path() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "brightroom-app.exe"
    } else {
        "brightroom-app"
    };
    let alt_name = if cfg!(windows) {
        "brightroom.exe"
    } else {
        "brightroom"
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
            root.join(exe_name),
            root.join(alt_name),
            root.join("bright-room/target/release").join(exe_name),
            root.join("bright-room/target/debug").join(exe_name),
            root.join("brightroom/target/release").join(exe_name),
            root.join("brightroom/target/debug").join(exe_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in [exe_name, alt_name] {
                let c = dir.join(name);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for env_key in ["LOCALAPPDATA", "ProgramFiles"] {
            if let Some(base) = std::env::var_os(env_key) {
                let c = PathBuf::from(base).join("BrightRoom").join(exe_name);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }

    None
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
            Path::new("/Applications/Adobe Lightroom Classic/Adobe Lightroom Classic.app/Contents/MacOS/Adobe Lightroom Classic"),
            Path::new("/Applications/Adobe Lightroom CC/Adobe Lightroom.app/Contents/MacOS/Adobe Lightroom"),
        ] {
            if candidate.is_file() {
                return Some(candidate.to_path_buf());
            }
        }
    }
    None
}

pub fn user_profile_path() -> PathBuf {
    if let Some(base) = BaseDirs::new() {
        return base.home_dir().join(".smart-cull").join("profile.json");
    }
    app_data_root().join("profile.json")
}

pub fn load_user_profile() -> UserProfile {
    let path = user_profile_path();
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(profile) = serde_json::from_str::<UserProfile>(&text) {
            return profile;
        }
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FolderSession {
    pub folder: String,
    pub items: HashMap<String, SavedItemState>,
    pub trash_history: Vec<TrashLogEntry>,
    pub auto_advance: bool,
    pub last_selected_file: Option<String>,
}

pub fn app_data_root() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("io", "smartcull", "SmartCull") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::temp_dir().join("smart-cull")
}

/// Resolves standard local data directories for sessions and disk thumbnail cache.
pub struct AppPaths {
    pub sessions_dir: PathBuf,
    pub thumb_cache_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        if let Some(proj) = ProjectDirs::from("io", "smartcull", "SmartCull") {
            let data = proj.data_local_dir().to_path_buf();
            let cache = proj.cache_dir().to_path_buf();
            return Self {
                sessions_dir: data.join("sessions"),
                thumb_cache_dir: cache.join("thumbs"),
            };
        }
        let fallback = std::env::temp_dir().join("smart-cull");
        Self {
            sessions_dir: fallback.join("sessions"),
            thumb_cache_dir: fallback.join("thumbs"),
        }
    }

    fn session_file_for(&self, folder: &Path) -> PathBuf {
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let hash = blake3::hash(canonical.to_string_lossy().as_bytes()).to_hex();
        self.sessions_dir.join(format!("{hash}.json"))
    }
}

pub fn load_folder_session(paths: &AppPaths, folder: &Path) -> FolderSession {
    let file = paths.session_file_for(folder);
    if let Ok(text) = fs::read_to_string(&file) {
        if let Ok(session) = serde_json::from_str::<FolderSession>(&text) {
            return session;
        }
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
    fs::create_dir_all(&paths.sessions_dir)?;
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
        assert_eq!(def.thumb_double_click_app, ThumbDoubleClickTarget::BrightRoom);
        assert!(def.lightroom_path.is_none());
        assert_eq!(def.inspector_width, 275.0);
        assert_eq!(def.filmstrip_height, 116.0);

        // Older partial profile JSON missing newer fields must deserialize with defaults.
        let legacy = r#"{"maximized": false, "window_size": [1280.0, 720.0]}"#;
        let parsed: UserProfile = serde_json::from_str(legacy).expect("legacy profile parse");
        assert!(!parsed.maximized);
        assert_eq!(parsed.window_size, [1280.0, 720.0]);
        assert!(parsed.show_focus_point);
        assert!(!parsed.subject_tracking_zoom);
        assert_eq!(parsed.thumb_double_click_app, ThumbDoubleClickTarget::BrightRoom);
        assert_eq!(parsed.inspector_width, 275.0);
        assert_eq!(parsed.filmstrip_height, 116.0);

        let mut custom = UserProfile::default();
        custom.subject_tracking_zoom = true;
        custom.thumb_double_click_app = ThumbDoubleClickTarget::Lightroom;
        custom.lightroom_path = Some(PathBuf::from("C:/Program Files/Adobe/Lightroom.exe"));
        let json = serde_json::to_string(&custom).expect("serialize profile");
        let roundtrip: UserProfile = serde_json::from_str(&json).expect("roundtrip profile");
        assert!(roundtrip.subject_tracking_zoom);
        assert_eq!(roundtrip.thumb_double_click_app, ThumbDoubleClickTarget::Lightroom);
        assert_eq!(roundtrip.lightroom_path, custom.lightroom_path);
    }

    #[test]
    fn autodetect_brightroom_finds_sibling_release_if_present() {
        let sibling = Path::new("../bright-room/target/release/brightroom-app.exe");
        if sibling.is_file() {
            let detected = autodetect_brightroom_path();
            assert!(detected.is_some(), "expected BrightRoom to be auto-detected");
            assert!(detected.unwrap().is_file());
        }
    }
}
