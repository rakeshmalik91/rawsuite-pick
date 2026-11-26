//! Non-destructive session persistence (flags, star ratings, preferences, and trash history)
//! stored in OS-standard local app data, plus optional XMP sidecar export.

use crate::model::{CullFlag, ImageEntry, TrashLogEntry};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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
