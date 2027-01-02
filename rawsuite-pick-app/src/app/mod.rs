//! RawSuite: Pick main GUI application: splash screen, multi-tab folder workspace, single-instance
//! IPC handling, GPU darkroom viewport, virtualized filmstrip/grid, large Flag/Reject/Star
//! controls, and Recycle-Bin-safe trash modal.

use crate::single_instance::{IpcCommand, SingleInstanceGuard};
use crossbeam_channel::{Receiver, unbounded};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};
use lru::LruCache;
use rawsuite_pick_core::model::{
    CullFlag, DecodeTier, DecodedFrame, FilterMode, FocusPoint, ImageEntry, ImageStats,
    MemoryBudgetStats, SortMode, TrashBatchKind, TrashLogEntry, ViewMode,
};
use rawsuite_pick_core::{
    GroupId, GroupingMode, GroupingOptions, GroupingResult, SimilaritySensitivity,
};
use rawsuite_pick_gpu::gpu_canvas::{
    GpuImageKey, GpuUploaderHandle, GpuViewportState, InspectionSettings, MAX_MAIN_VRAM_BYTES,
    ViewportPaintCallback,
};
use rawsuite_pick_io::batch_tools::{
    DuplicateScanResult, execute_rename_plan, find_exact_duplicates, plan_date_taken_renames,
};
use rawsuite_pick_io::grouping::group_similar_and_pick_sharpest_with_options;
use rawsuite_pick_io::export::{
    ExportFormat, ExportFormatKind, ExportSettings, ExportTargetDirMode,
    export_image_with_metadata, resolve_export_path,
};
use rawsuite_pick_io::persistence::{
    AppPaths, FullscreenPanelGeometry, FullscreenPanelsState, MAX_RECENT_FOLDERS,
    ThumbDoubleClickTarget, UserProfile, apply_session_to_entries, autodetect_gimp_path,
    autodetect_lightroom_path, autodetect_rawsuite_develop_path,
    autodetect_rawsuite_starstacker_path, export_xmp_sidecars, load_folder_ai_cache_with_mode,
    load_folder_session_with_mode, push_recent_folder, same_folder_path,
    save_folder_ai_cache_with_mode, save_folder_session_with_mode, save_user_profile,
};
use rawsuite_pick_io::pipeline::{
    ImagePipeline, MAX_MAIN_RAM_BYTES, MAX_THUMB_RAM_BYTES, PipelineEvent,
};
use rawsuite_pick_io::scanner::{scan_folder_fast, sort_entries};
use rawsuite_pick_io::trash_ops::{
    TrashOutcome, collect_trash_targets, move_paths_to_trash_with_progress,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod cache_maintenance;
mod file_ops;
mod filmstrip;
mod folder_tree;
mod fullscreen;
mod icons;
mod inspector;
mod lan_share;
mod modals;
mod shortcuts;
mod shortcuts_ui;
mod toolbar;
mod tray;
mod video;
mod viewport;
mod widgets;
mod updater;
mod win_shell;

use widgets::*;

const APP_ICON_512: &[u8] = include_bytes!("../../../resources/icons/rawsuite-pick-512.png");
const SPLASH_MIN_DURATION: Duration = Duration::from_millis(350);
const PREVIEW_MAX_EDGE: u32 = 3200;
const THUMB_MAX_EDGE: u32 = 320;
const MAX_GPU_THUMB_UPLOADS_PER_FRAME: usize = 6;
const UI_THUMB_TEX_CAP: usize = 450;
pub(super) const MAX_MULTI_COMPARE: usize = 5;

pub(super) fn is_supported_by_develop(path: &Path) -> bool {
    const DEVELOP_EXTS: &[&str] = &[
        // RAW
        "arw", "cr2", "cr3", "crw", "dng", "gpr", "erf", "fff", "iiq", "kdc", "dcr", "k25", "mef",
        "mos", "mrw", "nef", "nrw", "orf", "ori", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf",
        "srw", "x3f", "3fr",
        // Raster / HDR / layered / scientific (no video, SVG, or procreate)
        "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "avif", "heic", "heif", "bmp", "dib",
        "tif", "tiff", "jp2", "j2k", "jpf", "jxl", "tga", "icb", "vda", "pcx", "ppm", "pgm", "pbm",
        "pnm", "exr", "hdr", "rgbe", "pfm", "dpx", "cin", "dds", "ktx", "ktx2", "psd", "psb", "xcf",
        "afphoto", "kra", "clip", "pdn", "ora", "cpt", "ico", "cur", "icns", "qoi", "fits", "fit",
        "dcm", "dicom",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DEVELOP_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

pub(super) fn is_supported_by_lightroom(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            let ext = e.to_ascii_lowercase();
            rawsuite_pick_io::scanner::is_supported_extension(&ext)
                && !rawsuite_pick_io::scanner::is_video_extension(&ext)
        })
}

pub(super) fn is_supported_by_gimp(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            let ext = e.to_ascii_lowercase();
            rawsuite_pick_io::scanner::is_supported_extension(&ext)
                && !rawsuite_pick_io::scanner::is_video_extension(&ext)
                && !rawsuite_pick_io::scanner::is_raw_extension(&ext)
        })
}

enum ThumbContextAction {
    SetFlag(usize, CullFlag),
    SetRating(usize, u8),
    PinCompare(PathBuf, String),
    AddMultiCompare(PathBuf, String),
    MultiCompareSelected,
    EditInRawSuiteDevelop(PathBuf),
    EditInLightroom(PathBuf),
    EditInGimp(PathBuf),
    CopyFile(PathBuf),
    PasteFile,
    DuplicateFile(PathBuf),
    OpenContainingFolder(PathBuf),
    /// Move the selection (resolved from the right-clicked path) to an existing
    /// or to-be-created destination folder.
    MoveSelectedToFolder(PathBuf, PathBuf),
    /// Move the selection to a folder chosen in the OS file browser.
    MoveSelectedToFolderBrowse(PathBuf),
    /// Copy the selection (resolved from the right-clicked path) to an
    /// existing or to-be-created destination folder.
    CopySelectedToFolder(PathBuf, PathBuf),
    /// Copy the selection to a folder chosen in the OS file browser.
    CopySelectedToFolderBrowse(PathBuf),
    TrashSingle(usize, PathBuf),
}

fn open_containing_folder(path: &Path) {
    win_shell::reveal_file_in_explorer(path);
}

/// Renders one "Move/Copy selected to folder" submenu and returns `true`
/// when a destination was picked. Move lists the current folder's
/// `PICKED`/`REJECTED` shortcuts; Copy does not list them at all (nor in
/// its Recent section). Both list recent destinations (full path), sibling
/// folders, and **Browse…**.
#[allow(clippy::too_many_arguments)]
fn render_selected_transfer_menu(
    ui: &mut egui::Ui,
    icons: &icons::Icons,
    entry_path: &Path,
    source_dir: &Path,
    target_count: usize,
    is_copy: bool,
    recent_folders: &[PathBuf],
    out: &mut Option<ThumbContextAction>,
) -> bool {
    let verb = if is_copy { "Copy" } else { "Move" };
    let label = if target_count > 1 {
        format!(" {verb} selected to folder ({target_count})")
    } else {
        format!(" {verb} selected to folder")
    };
    let action_for = |dest: PathBuf| {
        if is_copy {
            ThumbContextAction::CopySelectedToFolder(entry_path.to_path_buf(), dest)
        } else {
            ThumbContextAction::MoveSelectedToFolder(entry_path.to_path_buf(), dest)
        }
    };
    let mut picked = false;
    let menu_label = (
        icons.image("folder", 14.0, Color32::WHITE),
        label,
    );
    ui.menu_button(menu_label, |ui| {
        let siblings = folder_tree::top_sibling_folders_of_image(entry_path, 10);
        let specials: Vec<PathBuf> = ["PICKED", "REJECTED"]
            .iter()
            .map(|special| source_dir.join(special))
            .collect();
        // Recent destinations (last 5 Browse-picked for this action): full
        // path as the label, unlike siblings which show only the name.
        // Folders already listed below (a sibling, or this folder's
        // PICKED/REJECTED) and folders that no longer exist are skipped
        // so the same destination never appears twice in this menu — for
        // Copy that also keeps PICKED/REJECTED out of Recent entirely.
        let recents: Vec<&PathBuf> = recent_folders
            .iter()
            .filter(|dest| {
                dest.is_dir()
                    && !siblings
                        .iter()
                        .chain(specials.iter())
                        .any(|listed| same_folder_path(listed, dest))
            })
            .take(MAX_RECENT_FOLDERS)
            .collect();
        if !recents.is_empty() {
            ui.label(RichText::new("Recent folders").strong().size(11.0));
            for dest in recents {
                if ui
                    .button((
                        icons.image("folder", 14.0, Color32::WHITE),
                        RichText::new(format!(" {}", dest.display())).size(11.0),
                    ))
                    .clicked()
                {
                    *out = Some(action_for(dest.clone()));
                    picked = true;
                }
            }
            ui.separator();
        }
        ui.label(RichText::new("Sibling folders").strong().size(11.0));
        if siblings.is_empty() {
            ui.label(RichText::new("(none)").italics().size(11.0));
        } else {
            for sibling in &siblings {
                let name = sibling
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("folder");
                if ui
                    .button((
                        icons.image("folder", 14.0, Color32::WHITE),
                        format!(" {name}"),
                    ))
                    .on_hover_text(sibling.display().to_string())
                    .clicked()
                {
                    *out = Some(action_for(sibling.clone()));
                    picked = true;
                }
            }
        }
        if !is_copy {
            ui.separator();
            for (special, dest) in ["PICKED", "REJECTED"].iter().zip(specials.iter()) {
                let label = if dest.is_dir() {
                    format!(" {special}")
                } else {
                    format!(" {special} (create if needed)")
                };
                if ui
                    .button((
                        icons.image("folder_plus", 14.0, Color32::WHITE),
                        label,
                    ))
                    .on_hover_text(dest.display().to_string())
                    .clicked()
                {
                    *out = Some(action_for(dest.clone()));
                    picked = true;
                }
            }
        }
        ui.separator();
        if ui
            .button((
                icons.image("folder_open", 16.0, Color32::WHITE),
                " Browse for folder…",
            ))
            .on_hover_text(format!(
                "Open file browser to choose the destination folder to {verb_lower} to",
                verb_lower = verb.to_ascii_lowercase()
            ))
            .clicked()
        {
            *out = Some(if is_copy {
                ThumbContextAction::CopySelectedToFolderBrowse(entry_path.to_path_buf())
            } else {
                ThumbContextAction::MoveSelectedToFolderBrowse(entry_path.to_path_buf())
            });
            picked = true;
        }
    });
    picked
}

#[allow(clippy::too_many_arguments)]
fn render_thumb_context_menu(
    ui: &mut egui::Ui,
    icons: &icons::Icons,
    shortcuts: &rawsuite_pick_io::keybindings::ShortcutMap,
    entry_idx: usize,
    entry: &ImageEntry,
    has_paste_file: bool,
    has_active_folder: bool,
    has_develop: bool,
    has_lightroom: bool,
    has_gimp: bool,
    move_target_count: usize,
    recent_move_folders: &[PathBuf],
    recent_copy_folders: &[PathBuf],
    out: &mut Option<ThumbContextAction>,
) {
    use rawsuite_pick_io::keybindings::ShortcutAction;
    ui.label(RichText::new(&entry.file_name).strong().size(12.0));
    ui.separator();
    if ui
        .button((
            icons.image("check", 16.0, Color32::from_rgb(52, 211, 153)),
            shortcuts.tooltip(" Flag / Pick", ShortcutAction::Pick),
        ))
        .clicked()
    {
        *out = Some(ThumbContextAction::SetFlag(entry_idx, CullFlag::Picked));
        ui.close();
    }
    if ui
        .button((
            icons.image("x", 16.0, Color32::from_rgb(248, 113, 113)),
            shortcuts.tooltip(" Reject", ShortcutAction::Reject),
        ))
        .clicked()
    {
        *out = Some(ThumbContextAction::SetFlag(entry_idx, CullFlag::Rejected));
        ui.close();
    }
    if ui
        .button((
            icons.image("circle", 16.0, Color32::from_rgb(226, 232, 240)),
            shortcuts.tooltip(" Unmark", ShortcutAction::Unmark),
        ))
        .clicked()
    {
        *out = Some(ThumbContextAction::SetFlag(entry_idx, CullFlag::Unmarked));
        ui.close();
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Stars:");
        for r in 0..=5u8 {
            if ui
                .selectable_label(entry.rating == r, format!("{r}"))
                .clicked()
            {
                *out = Some(ThumbContextAction::SetRating(entry_idx, r));
                ui.close();
            }
        }
    });
    ui.separator();
    if ui.button("Pin as Compare A").clicked() {
        *out = Some(ThumbContextAction::PinCompare(
            entry.path.clone(),
            entry.file_name.clone(),
        ));
        ui.close();
    }
    if ui
        .button(shortcuts.tooltip("Pin to Multi-Compare", ShortcutAction::PinMultiCompare))
        .clicked()
    {
        *out = Some(ThumbContextAction::AddMultiCompare(
            entry.path.clone(),
            entry.file_name.clone(),
        ));
        ui.close();
    }
    if move_target_count >= 2
        && ui
            .button(shortcuts.tooltip(
                &format!("Multi-Compare Selected ({move_target_count})"),
                ShortcutAction::ViewMultiCompare,
            ))
            .clicked()
    {
        *out = Some(ThumbContextAction::MultiCompareSelected);
        ui.close();
    }
    if has_develop {
        let develop_supported = is_supported_by_develop(&entry.path);
        let resp = ui.add_enabled(
            develop_supported,
            egui::Button::new((
                icons.image("palette", 16.0, Color32::WHITE),
                " Open in RawSuite: Develop",
            )),
        );
        let resp = if develop_supported {
            resp
        } else {
            resp.on_disabled_hover_text("File format is not supported by RawSuite: Develop")
        };
        if resp.clicked() {
            *out = Some(ThumbContextAction::EditInRawSuiteDevelop(
                entry.path.clone(),
            ));
            ui.close();
        }
    }
    if has_lightroom {
        let lr_supported = is_supported_by_lightroom(&entry.path);
        let resp = ui.add_enabled(
            lr_supported,
            egui::Button::new((
                icons.image("camera", 16.0, Color32::WHITE),
                " Open in Lightroom",
            )),
        );
        let resp = if lr_supported {
            resp
        } else {
            resp.on_disabled_hover_text(
                "Only images and RAW images can be opened in Lightroom",
            )
        };
        if resp.clicked() {
            *out = Some(ThumbContextAction::EditInLightroom(entry.path.clone()));
            ui.close();
        }
    }
    if has_gimp {
        let gimp_supported = is_supported_by_gimp(&entry.path);
        let resp = ui.add_enabled(
            gimp_supported,
            egui::Button::new((
                icons.image("brush", 16.0, Color32::WHITE),
                " Open in GIMP",
            )),
        );
        let resp = if gimp_supported {
            resp
        } else {
            resp.on_disabled_hover_text("Only non-RAW images can be opened in GIMP")
        };
        if resp.clicked() {
            *out = Some(ThumbContextAction::EditInGimp(entry.path.clone()));
            ui.close();
        }
    }
    ui.separator();
    if ui
        .button(shortcuts.tooltip("Copy File", ShortcutAction::CopyFile))
        .clicked()
    {
        *out = Some(ThumbContextAction::CopyFile(entry.path.clone()));
        ui.close();
    }
    if ui
        .add_enabled(
            has_paste_file && has_active_folder,
            egui::Button::new(shortcuts.tooltip("Paste File", ShortcutAction::PasteFile)),
        )
        .clicked()
    {
        *out = Some(ThumbContextAction::PasteFile);
        ui.close();
    }
    if ui.button("Duplicate File").clicked() {
        *out = Some(ThumbContextAction::DuplicateFile(entry.path.clone()));
        ui.close();
    }
    if let Some(source_dir) = entry.path.parent() {
        let copy_picked = render_selected_transfer_menu(
            ui,
            icons,
            &entry.path,
            source_dir,
            move_target_count,
            true,
            recent_copy_folders,
            out,
        );
        let move_picked = render_selected_transfer_menu(
            ui,
            icons,
            &entry.path,
            source_dir,
            move_target_count,
            false,
            recent_move_folders,
            out,
        );
        if copy_picked || move_picked {
            ui.close();
        }
    }
    ui.separator();
    if ui
        .button((
            icons.image("folder_open", 16.0, Color32::WHITE),
            " Open Containing Folder",
        ))
        .clicked()
    {
        *out = Some(ThumbContextAction::OpenContainingFolder(entry.path.clone()));
        ui.close();
    }
    ui.separator();
    if ui
        .button((
            icons.image("trash", 16.0, Color32::from_rgb(248, 113, 113)),
            RichText::new(" Move to Recycle Bin").color(Color32::from_rgb(248, 113, 113)),
        ))
        .clicked()
    {
        *out = Some(ThumbContextAction::TrashSingle(
            entry_idx,
            entry.path.clone(),
        ));
        ui.close();
    }
}

struct PendingTrashModal {
    kind: TrashBatchKind,
    targets: Vec<PathBuf>,
}

struct ActiveTrashJob {
    tab_id: u64,
    total: usize,
    done: Arc<std::sync::atomic::AtomicUsize>,
    rx: Receiver<TrashOutcome>,
}

enum ToolJobResult {
    Renamed {
        tab_id: u64,
        result: Result<Vec<(PathBuf, PathBuf)>, String>,
    },
    DuplicatesFound {
        tab_id: u64,
        result: DuplicateScanResult,
    },
    SimilarGrouped {
        tab_id: u64,
        result: GroupingResult,
    },
}

struct ActiveToolJob {
    label: &'static str,
    done: Arc<std::sync::atomic::AtomicUsize>,
    total: Arc<std::sync::atomic::AtomicUsize>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<ToolJobResult>,
}

struct ToastNotice {
    message: String,
    is_error: bool,
    expires_at: Instant,
}

enum ScanResultMsg {
    Finished {
        tab_id: u64,
        folder: PathBuf,
        entries: Vec<ImageEntry>,
        elapsed_ms: f32,
    },
    FolderRefresh {
        tab_id: u64,
        folder: PathBuf,
        entries: Vec<ImageEntry>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrefsTab {
    ExternalEditors,
    Workspace,
    FullscreenControls,
    Shortcuts,
    FileAssociations,
    Cache,
    Updates,
}

struct ExportJobResult {
    out_path: PathBuf,
    width: u32,
    height: u32,
    elapsed_ms: f32,
    error: Option<String>,
}

struct EditorLaunchState {
    editor_name: String,
    target_name: String,
    started_at: Instant,
    child: Option<std::process::Child>,
}

struct FolderTab {
    id: u64,
    title: String,
    folder: Option<PathBuf>,
    recursive_scan: bool,
    is_scanning: bool,
    needs_scan: bool,
    pending_select_file: Option<String>,
    all_entries: Vec<ImageEntry>,
    visible_indices: Vec<usize>,
    selected_visible_pos: usize,
    selected_paths: HashSet<PathBuf>,
    /// Range anchor for `Shift+Click` / `Shift+←/→`, tracked by path so it keeps
    /// pointing at the same file across list rebuilds, sorts, and folder reloads.
    selection_anchor_path: Option<PathBuf>,
    nav_direction: isize,
    filter_mode: FilterMode,
    sort_mode: SortMode,
    search_query: String,
    duplicate_paths: HashSet<PathBuf>,
    grouping_result: Option<GroupingResult>,
    stack_groups: bool,
    expanded_stacks: HashSet<GroupId>,
    trash_history: Vec<TrashLogEntry>,
    folder_history: folder_tree::FolderNavHistory,
    session_dirty: bool,
    last_session_save: Instant,
}

impl FolderTab {
    fn new(id: u64, folder: Option<PathBuf>) -> Self {
        let title = folder
            .as_ref()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Empty Tab".to_string());
        let folder_history = folder_tree::FolderNavHistory::with_initial(folder.clone());
        Self {
            id,
            title,
            folder,
            recursive_scan: false,
            is_scanning: false,
            needs_scan: false,
            pending_select_file: None,
            all_entries: Vec::new(),
            visible_indices: Vec::new(),
            selected_visible_pos: 0,
            selected_paths: HashSet::new(),
            selection_anchor_path: None,
            nav_direction: 1,
            filter_mode: FilterMode::All,
            sort_mode: SortMode::FileName,
            search_query: String::new(),
            duplicate_paths: HashSet::new(),
            grouping_result: None,
            stack_groups: false,
            expanded_stacks: HashSet::new(),
            trash_history: Vec::new(),
            folder_history,
            session_dirty: false,
            last_session_save: Instant::now(),
        }
    }

    fn selected_entry(&self) -> Option<&ImageEntry> {
        let idx = *self.visible_indices.get(self.selected_visible_pos)?;
        self.all_entries.get(idx)
    }

    fn selected_entries_in_order(&self) -> Vec<&ImageEntry> {
        if self.selected_paths.len() > 1 {
            let entries: Vec<&ImageEntry> = self
                .visible_indices
                .iter()
                .filter_map(|&idx| self.all_entries.get(idx))
                .filter(|e| self.selected_paths.contains(&e.path))
                .collect();
            if !entries.is_empty() {
                return entries;
            }
        }
        self.selected_entry().into_iter().collect()
    }

    fn selected_all_index(&self) -> Option<usize> {
        self.visible_indices.get(self.selected_visible_pos).copied()
    }

    fn counts(&self) -> (usize, usize, usize) {
        let mut picked = 0usize;
        let mut unmarked = 0usize;
        let mut rejected = 0usize;
        for e in &self.all_entries {
            match e.flag {
                CullFlag::Picked => picked += 1,
                CullFlag::Unmarked => unmarked += 1,
                CullFlag::Rejected => rejected += 1,
            }
        }
        (picked, unmarked, rejected)
    }

    fn rebuild_visible_list(&mut self, prefer_file_name: Option<&str>) {
        let prev_name = prefer_file_name
            .map(str::to_string)
            .or_else(|| self.selected_entry().map(|e| e.file_name.clone()));

        let q = self.search_query.trim().to_ascii_lowercase();
        let grouping = self.grouping_result.as_ref();
        let stack_groups = self.stack_groups;
        let expanded_stacks = &self.expanded_stacks;
        self.visible_indices = self
            .all_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.filter_mode.matches(e.flag, e.rating))
            .filter(|(_, e)| match self.filter_mode {
                FilterMode::Grouped => {
                    grouping.is_some_and(|g| g.assignments.contains_key(&e.path))
                }
                FilterMode::BestPerGroup => grouping.is_some_and(|g| {
                    g.assignments
                        .get(&e.path)
                        .is_some_and(|a| a.is_best)
                }),
                _ => true,
            })
            .filter(|(_, e)| q.is_empty() || e.file_name.to_ascii_lowercase().contains(&q))
            .map(|(idx, _)| idx)
            .collect();

        if stack_groups && self.filter_mode != FilterMode::BestPerGroup
            && let Some(g) = grouping
        {
            // For each collapsed group, pick one representative among the matching entries:
            // prefer `is_best`, otherwise fall back to the lowest-rank matching member so
            // active filters never hide an entire stack.
            let mut collapsed_rep: HashMap<GroupId, (usize, bool, usize)> = HashMap::new();
            for &idx in &self.visible_indices {
                if let Some(assign) = g.assignments.get(&self.all_entries[idx].path)
                    && !expanded_stacks.contains(&assign.group_id)
                {
                    let candidate = (idx, assign.is_best, assign.rank);
                    collapsed_rep
                        .entry(assign.group_id)
                        .and_modify(|best| {
                            let replace = (!best.1 && candidate.1)
                                || (best.1 == candidate.1 && candidate.2 < best.2);
                            if replace {
                                *best = candidate;
                            }
                        })
                        .or_insert(candidate);
                }
            }
            self.visible_indices.retain(|&idx| {
                let Some(assign) = g.assignments.get(&self.all_entries[idx].path) else {
                    return true;
                };
                if expanded_stacks.contains(&assign.group_id) {
                    return true;
                }
                collapsed_rep
                    .get(&assign.group_id)
                    .is_some_and(|&(rep_idx, _, _)| rep_idx == idx)
            });
        }

        if self.filter_mode == FilterMode::Grouped {
            if let Some(g) = self.grouping_result.as_ref() {
                self.visible_indices.sort_by_key(|&idx| {
                    g.assignments
                        .get(&self.all_entries[idx].path)
                        .map(|a| (a.group_id.0, a.rank))
                        .unwrap_or((u32::MAX, usize::MAX))
                });
            }
        } else if self.stack_groups && !self.expanded_stacks.is_empty()
            && let Some(g) = self.grouping_result.as_ref() {
                let mut by_exp_group: HashMap<GroupId, Vec<usize>> = HashMap::new();
                for &idx in &self.visible_indices {
                    if let Some(a) = g.assignments.get(&self.all_entries[idx].path)
                        && self.expanded_stacks.contains(&a.group_id) {
                            by_exp_group.entry(a.group_id).or_default().push(idx);
                        }
                }
                for list in by_exp_group.values_mut() {
                    list.sort_by_key(|&idx| {
                        g.assignments
                            .get(&self.all_entries[idx].path)
                            .map(|a| a.rank)
                            .unwrap_or(usize::MAX)
                    });
                }
                let mut reordered = Vec::with_capacity(self.visible_indices.len());
                let mut emitted_groups: HashSet<GroupId> = HashSet::new();
                for &idx in &self.visible_indices {
                    if let Some(a) = g.assignments.get(&self.all_entries[idx].path)
                        && self.expanded_stacks.contains(&a.group_id) {
                            if emitted_groups.insert(a.group_id)
                                && let Some(list) = by_exp_group.get(&a.group_id) {
                                    reordered.extend_from_slice(list);
                                }
                            continue;
                        }
                    reordered.push(idx);
                }
                self.visible_indices = reordered;
            }

        let valid_paths: HashSet<&PathBuf> = self
            .visible_indices
            .iter()
            .filter_map(|&idx| self.all_entries.get(idx).map(|e| &e.path))
            .collect();
        self.selected_paths.retain(|p| valid_paths.contains(p));

        if self.visible_indices.is_empty() {
            self.selected_visible_pos = 0;
            return;
        }

        if let Some(name) = prev_name
            && let Some(pos) = self
                .visible_indices
                .iter()
                .position(|&idx| self.all_entries[idx].file_name.eq_ignore_ascii_case(&name))
            {
                self.selected_visible_pos = pos;
                return;
            }
        self.selected_visible_pos = self
            .selected_visible_pos
            .min(self.visible_indices.len() - 1);
    }

    fn nearest_surviving_visible_name(&self, moved_set: &HashSet<PathBuf>) -> Option<String> {
        let len = self.visible_indices.len();
        if len == 0 {
            return None;
        }
        let pos = self.selected_visible_pos.min(len - 1);
        let at_pos = &self.all_entries[self.visible_indices[pos]];
        if !moved_set.contains(&at_pos.path) {
            return Some(at_pos.file_name.clone());
        }
        for offset in 1..len {
            if pos + offset < len {
                let e = &self.all_entries[self.visible_indices[pos + offset]];
                if !moved_set.contains(&e.path) {
                    return Some(e.file_name.clone());
                }
            }
            if offset <= pos {
                let e = &self.all_entries[self.visible_indices[pos - offset]];
                if !moved_set.contains(&e.path) {
                    return Some(e.file_name.clone());
                }
            }
        }
        None
    }

    fn retain_after_trash(&mut self, moved_set: &HashSet<PathBuf>) {
        let preferred_name = self.nearest_surviving_visible_name(moved_set);
        self.all_entries.retain(|e| !moved_set.contains(&e.path));
        self.duplicate_paths.retain(|p| !moved_set.contains(p));
        if let Some(g) = &mut self.grouping_result {
            g.assignments.retain(|p, _| !moved_set.contains(p));
            for grp in &mut g.groups {
                grp.member_paths.retain(|p| !moved_set.contains(p));
                grp.scores.retain(|s| !moved_set.contains(&s.path));
            }
            g.groups.retain(|grp| grp.member_paths.len() >= 2);
        }
        self.session_dirty = true;
        self.rebuild_visible_list(preferred_name.as_deref());
    }

    fn is_path_selected(&self, path: &Path, vis_pos: usize) -> bool {
        if self.selected_paths.len() > 1 {
            self.selected_paths.contains(path)
        } else {
            vis_pos == self.selected_visible_pos
        }
    }

    fn clear_multi_selection_to_current(&mut self) {
        let current_path = self.selected_entry().map(|e| e.path.clone());
        self.selected_paths.clear();
        if let Some(path) = current_path {
            self.selected_paths.insert(path.clone());
            self.selection_anchor_path = Some(path);
        }
    }

    fn select_all_visible(&mut self) {
        self.selected_paths = self
            .visible_indices
            .iter()
            .filter_map(|&idx| self.all_entries.get(idx).map(|e| e.path.clone()))
            .collect();
        self.selection_anchor_path = self.selected_entry().map(|e| e.path.clone());
    }

    fn select_with_modifiers(&mut self, vis_pos: usize, modifiers: egui::Modifiers) {
        let len = self.visible_indices.len();
        if len == 0 {
            return;
        }
        let clamped = vis_pos.min(len - 1);
        let Some(&entry_idx) = self.visible_indices.get(clamped) else {
            return;
        };
        let clicked_path = self.all_entries[entry_idx].path.clone();

        if modifiers.shift {
            let anchor = self
                .selection_anchor_path
                .as_ref()
                .and_then(|anchor_path| {
                    self.visible_indices
                        .iter()
                        .position(|&idx| &self.all_entries[idx].path == anchor_path)
                })
                .unwrap_or_else(|| self.selected_visible_pos.min(len - 1));
            // Persist the resolved anchor. Without this, a fresh tab (anchor
            // still `None` after the folder opens) re-anchored at the current
            // thumbnail on every Shift+←/→ press, collapsing the range to the
            // latest two thumbnails instead of growing it from the start point.
            self.selection_anchor_path = self
                .visible_indices
                .get(anchor)
                .and_then(|&idx| self.all_entries.get(idx))
                .map(|e| e.path.clone());
            let lo = anchor.min(clamped);
            let hi = anchor.max(clamped);
            self.selected_paths = (lo..=hi)
                .filter_map(|p| {
                    self.visible_indices
                        .get(p)
                        .and_then(|&idx| self.all_entries.get(idx))
                        .map(|e| e.path.clone())
                })
                .collect();
            self.selected_visible_pos = clamped;
        } else if modifiers.command {
            self.selection_anchor_path = Some(clicked_path.clone());
            if self.selected_paths.is_empty()
                && let Some(cur) = self.selected_entry() {
                    self.selected_paths.insert(cur.path.clone());
                }
            if !self.selected_paths.remove(&clicked_path) {
                self.selected_paths.insert(clicked_path);
            }
            if self.selected_paths.is_empty()
                && let Some(e) = self.all_entries.get(entry_idx) {
                    self.selected_paths.insert(e.path.clone());
                }
            self.selected_visible_pos = clamped;
        } else {
            self.selection_anchor_path = Some(clicked_path.clone());
            self.selected_visible_pos = clamped;
            self.selected_paths.clear();
            self.selected_paths.insert(clicked_path);
        }
    }

    /// Moves the active position by `delta`, extending (or shrinking) the selection
    /// from the anchor position — the keyboard equivalent of `Shift+Click` / `Shift+←/→`.
    /// Returns `true` when the active position actually changed.
    fn extend_selection_by(&mut self, delta: isize) -> bool {
        let len = self.visible_indices.len();
        if len == 0 {
            return false;
        }
        let prev = self.selected_visible_pos.min(len - 1);
        let next = (prev as isize + delta).clamp(0, len as isize - 1) as usize;
        if next != prev {
            self.nav_direction = if next > prev { 1 } else { -1 };
        }
        self.select_with_modifiers(
            next,
            egui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        next != prev
    }

    /// Updates the selected entry's flag (or all multi-selected entries) and returns `(rebuilt_filter, should_step_next)`.
    fn apply_flag(&mut self, flag: CullFlag, auto_advance: bool) -> (bool, bool) {
        if self.selected_paths.len() > 1 {
            for entry in &mut self.all_entries {
                if self.selected_paths.contains(&entry.path) {
                    entry.flag = flag;
                }
            }
            self.session_dirty = true;
            if self.filter_mode != FilterMode::All {
                self.rebuild_visible_list(None);
                return (true, false);
            }
            return (false, false);
        }
        let Some(all_idx) = self.selected_all_index() else {
            return (false, false);
        };
        if let Some(entry) = self.all_entries.get_mut(all_idx) {
            entry.flag = flag;
            self.session_dirty = true;
        }
        if self.filter_mode != FilterMode::All {
            self.rebuild_visible_list(None);
            (true, false)
        } else {
            (false, auto_advance)
        }
    }

    /// Updates the selected entry's star rating (or all multi-selected entries) and returns `(rebuilt_filter, should_step_next)`.
    fn apply_rating(&mut self, rating: u8, auto_advance: bool) -> (bool, bool) {
        let clamped_rating = rating.min(5);
        if self.selected_paths.len() > 1 {
            for entry in &mut self.all_entries {
                if self.selected_paths.contains(&entry.path) {
                    entry.rating = clamped_rating;
                }
            }
            self.session_dirty = true;
            if matches!(self.filter_mode, FilterMode::MinStars(_)) {
                self.rebuild_visible_list(None);
                return (true, false);
            }
            return (false, false);
        }
        let Some(all_idx) = self.selected_all_index() else {
            return (false, false);
        };
        if let Some(entry) = self.all_entries.get_mut(all_idx) {
            entry.rating = clamped_rating;
            self.session_dirty = true;
        }
        if matches!(self.filter_mode, FilterMode::MinStars(_)) {
            self.rebuild_visible_list(None);
            (true, false)
        } else {
            (false, auto_advance && clamped_rating > 0)
        }
    }
}

pub struct RawSuitePickApp {
    app_paths: AppPaths,
    cache_cleanup_tx: crossbeam_channel::Sender<cache_maintenance::Command>,
    cache_cleanup_rx: Receiver<cache_maintenance::Event>,
    pipeline: ImagePipeline,
    video_playback: Option<video::VideoPlayback>,
    video_generation: u64,
    active_video_path: Option<PathBuf>,
    video_texture: Option<egui::TextureHandle>,
    video_duration: Option<f64>,
    video_playing: bool,
    gpu_uploader: Option<GpuUploaderHandle>,
    gpu_summary: String,
    max_gpu_dim: u32,
    _instance_guard: Option<SingleInstanceGuard>,
    freeze_watchdog: crate::logging::FreezeWatchdog,
    wgpu_render_state: Option<eframe::egui_wgpu::RenderState>,
    lan_share: Option<lan_share::LanShareServer>,
    lan_share_renderer: Option<lan_share::LanShareRenderer>,
    lan_share_status: String,
    lan_share_dirty: bool,
    ipc_rx: Option<Receiver<IpcCommand>>,
    system_tray: Option<tray::SystemTray>,

    // Splash screen state
    show_splash: bool,
    splash_started_at: Instant,
    splash_logo: Option<egui::TextureHandle>,
    icons: icons::Icons,

    // Multi-tab folder workspaces
    tabs: Vec<FolderTab>,
    active_tab_idx: usize,
    next_tab_id: u64,
    thumb_epoch: u64,
    scan_tx: crossbeam_channel::Sender<ScanResultMsg>,
    scan_rx: Receiver<ScanResultMsg>,

    // Global UI preferences & user profile
    profile: UserProfile,
    profile_dirty: bool,
    last_profile_save: Instant,
    view_mode: ViewMode,
    auto_advance: bool,
    show_tab_bar: bool,
    show_top_toolbar: bool,
    show_filmstrip: bool,
    show_action_dock: bool,
    show_inspector: bool,
    show_folder_tree: bool,
    show_focus_point: bool,
    subject_tracking_zoom: bool,
    inspector_width: f32,
    folder_tree_width: f32,
    dir_tree_cache: HashMap<PathBuf, (Vec<PathBuf>, usize)>,
    dir_tree_pending: HashSet<PathBuf>,
    pending_open_folder: Option<PathBuf>,
    sibling_count_folder: Option<PathBuf>,
    sibling_count_entered_at: Option<Instant>,
    sibling_count_triggered_for: Option<PathBuf>,
    dir_tree_tx: crossbeam_channel::Sender<(PathBuf, Vec<PathBuf>, usize)>,
    dir_tree_rx: Receiver<(PathBuf, Vec<PathBuf>, usize)>,
    cached_drive_roots: Vec<folder_tree::DriveRoot>,
    cached_drive_roots_at: Option<Instant>,
    drive_roots_pending: bool,
    drive_roots_tx: crossbeam_channel::Sender<Vec<folder_tree::DriveRoot>>,
    drive_roots_rx: Receiver<Vec<folder_tree::DriveRoot>>,
    scroll_folder_tree_to_active: bool,
    filmstrip_height: f32,
    last_filmstrip_step_w: f32,
    is_fullscreen: bool,
    pending_startup_fullscreen: bool,
    fullscreen_panels: FullscreenPanelsState,
    fullscreen_panels_by_screen: std::collections::BTreeMap<String, FullscreenPanelsState>,
    in_lan_share_pass: bool,
    active_fullscreen_screen_key: Option<String>,
    show_help_modal: bool,
    show_about_modal: bool,
    show_preferences_modal: bool,
    explorer_context_menu_enabled: Option<bool>,
    associated_extensions: Option<Vec<String>>,
    auto_check_updates: bool,
    last_update_check_unix: u64,
    update_check_started: bool,
    update_busy: bool,
    update_rx: Option<Receiver<updater::UpdateEvent>>,
    update_status: String,
    update_available: Option<updater::ReleaseInfo>,
    egui_ctx: egui::Context,
    show_export_modal: bool,
    is_exporting: bool,
    export_total: usize,
    export_done: usize,
    export_errors: usize,
    export_remaining: usize,
    export_started_at: Option<Instant>,
    show_close_during_export_modal: bool,
    exit_after_export: bool,
    allow_close_with_active_export: bool,
    export_tx: crossbeam_channel::Sender<ExportJobResult>,
    export_rx: Receiver<ExportJobResult>,
    prefs_tab: PrefsTab,
    shortcut_settings: shortcuts_ui::ShortcutSettingsState,
    rawsuite_develop_path_buf: String,
    rawsuite_starstacker_path_buf: String,
    lightroom_path_buf: String,
    gimp_path_buf: String,
    thumb_double_click_app: ThumbDoubleClickTarget,
    section_open_states: BTreeMap<String, bool>,
    store_culling_data_in_working_folder: bool,
    export_settings: ExportSettings,

    // Viewport zoom / pan / swipe / GPU shader controls
    zoom: f32,
    pan_norm: Vec2,
    minimap_collapsed: bool,
    fit_mode: bool,
    pending_zoom_100: Option<(PathBuf, Vec2)>,
    last_viewport_size: Vec2,
    swipe_accum_x: f32,
    swipe_triggered: bool,
    last_wheel_swipe_at: Instant,
    swipe_navigation_enabled: bool,
    full_raw_demosaic: bool,
    load_full_res_on_zoom: bool,
    inspection: InspectionSettings,

    // Telemetry for image & thumbnail load times
    thumbs_loaded_for_tab: HashSet<PathBuf>,
    last_thumb_load_ms: f32,
    avg_thumb_load_ms: f32,
    main_is_loading: bool,
    main_load_started_at: Instant,
    last_main_load_ms: f32,

    // Bounded UI thumbnail texture cache & active frames
    thumb_textures: LruCache<PathBuf, egui::TextureHandle>,
    pending_thumb_frames: HashMap<PathBuf, DecodedFrame>,
    current_frame: Option<DecodedFrame>,
    compare_frame: Option<DecodedFrame>,
    pinned_compare_path: Option<PathBuf>,
    pinned_compare_focus: Option<FocusPoint>,
    multi_compare_pins: Vec<(PathBuf, Option<FocusPoint>)>,
    multi_compare_frames: HashMap<PathBuf, DecodedFrame>,
    multi_compare_splits: Vec<f32>,
    active_decode_error: Option<(PathBuf, String)>,
    scroll_filmstrip_to_selected: bool,

    // Confirmation & Notifications
    pending_trash_modal: Option<PendingTrashModal>,
    active_trash_job: Option<ActiveTrashJob>,
    active_tool_job: Option<ActiveToolJob>,
    sort_mode: SortMode,
    grouping_mode: GroupingMode,
    grouping_burst_gap_ms: i64,
    grouping_pick_sharpest: bool,
    grouping_pick_count: usize,
    similarity_sensitivity: SimilaritySensitivity,
    similarity_custom_thresh: f32,
    include_ungrouped_in_picks: bool,
    external_app_launch: Option<EditorLaunchState>,
    last_folder_watch: Instant,
    folder_watch_in_flight: bool,
    file_clipboard: Option<PathBuf>,
    toast: Option<ToastNotice>,
}

impl RawSuitePickApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_folders: Vec<PathBuf>,
        skip_splash: bool,
        ipc_rx: Option<Receiver<IpcCommand>>,
        instance_guard: Option<SingleInstanceGuard>,
        profile: UserProfile,
    ) -> Self {
        apply_darkroom_theme(&cc.egui_ctx);
        let icon_set = icons::Icons::load(&cc.egui_ctx);
        let system_tray = match tray::SystemTray::new(&cc.egui_ctx, APP_ICON_512, "RawSuite: Pick")
        {
            Ok(tray) => Some(tray),
            Err(error) => {
                tracing::error!("Could not initialize system tray: {error}");
                None
            }
        };

        let mut gpu_summary = "Software / Default GPU".to_string();
        let mut max_gpu_dim = 8192u32;
        let mut gpu_uploader = None;
        if let Some(render_state) = &cc.wgpu_render_state {
            GpuViewportState::init(render_state, cc.egui_ctx.clone());
            let renderer = render_state.renderer.read();
            if let Some(gpu_state) = renderer.callback_resources.get::<GpuViewportState>() {
                gpu_summary = gpu_state.gpu_summary();
                max_gpu_dim = gpu_state.max_texture_dim();
                gpu_uploader = Some(gpu_state.uploader_handle());
            }
        }

        let app_paths = AppPaths::resolve();
        let (cache_cleanup_tx, cache_cleanup_rx) = cache_maintenance::start_worker(
            app_paths.thumb_cache_dir.clone(),
            app_paths.sessions_dir.clone(),
            cache_maintenance::CacheSettings::new(
                profile.cache_max_age_days,
                profile.cache_max_size_mb,
            ),
        );
        let pipeline = ImagePipeline::new(
            cc.egui_ctx.clone(),
            Some(app_paths.thumb_cache_dir.clone()),
            THUMB_MAX_EDGE,
        );
        let video_playback = match video::VideoPlayback::new(cc.egui_ctx.clone()) {
            Ok(playback) => Some(playback),
            Err(error) => {
                tracing::error!("Could not start video playback worker: {error}");
                None
            }
        };

        let show_splash = !skip_splash && initial_folders.is_empty();
        let splash_logo = if show_splash {
            load_rgba_texture(&cc.egui_ctx, "rawsuite_pick_logo", APP_ICON_512)
        } else {
            None
        };
        let (scan_tx, scan_rx) = unbounded();
        let (export_tx, export_rx) = unbounded();

        let view_mode = match profile.view_mode {
            ViewMode::Compare | ViewMode::MultiCompare => ViewMode::Loupe,
            other => other,
        };
        let auto_advance = profile.auto_advance;
        let show_tab_bar = profile.show_tab_bar;
        let show_top_toolbar = profile.show_top_toolbar;
        let show_filmstrip = profile.show_filmstrip;
        let show_action_dock = profile.show_action_dock;
        let start_fullscreen = profile.fullscreen;
        let fullscreen_panels = profile.fullscreen_panels.clone();
        let fullscreen_panels_by_screen = profile.fullscreen_panels_by_screen.clone();
        let show_inspector = profile.show_inspector;
        let show_folder_tree = profile.show_folder_tree;
        let show_focus_point = profile.show_focus_point;
        let subject_tracking_zoom = profile.subject_tracking_zoom;
        let inspector_width = profile.inspector_width.clamp(230.0, 600.0);
        let folder_tree_width = profile.folder_tree_width.clamp(170.0, 380.0);
        let filmstrip_height = profile.filmstrip_height.clamp(84.0, 260.0);
        let mut saved_folders: Vec<PathBuf> = Vec::new();
        let mut saved_files: Vec<Option<String>> = Vec::new();
        for (idx, p) in profile.last_opened_folders.iter().enumerate() {
            if !p.as_os_str().is_empty() {
                saved_folders.push(p.clone());
                saved_files.push(profile.last_opened_files.get(idx).cloned().flatten());
            }
        }
        let saved_active_idx = profile.active_folder_index;
        let detected_rawsuite_develop = profile
            .rawsuite_develop_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_rawsuite_develop_path);
        let rawsuite_develop_path_buf = detected_rawsuite_develop
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let detected_rawsuite_starstacker = profile
            .rawsuite_starstacker_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_rawsuite_starstacker_path);
        let rawsuite_starstacker_path_buf = detected_rawsuite_starstacker
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut profile = profile;
        profile.rawsuite_develop_path = detected_rawsuite_develop;
        profile.rawsuite_starstacker_path = detected_rawsuite_starstacker;

        let detected_lightroom = profile
            .lightroom_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_lightroom_path);
        let lightroom_path_buf = detected_lightroom
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        profile.lightroom_path = detected_lightroom;

        let detected_gimp = profile
            .gimp_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_gimp_path);
        let gimp_path_buf = detected_gimp
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        profile.gimp_path = detected_gimp;

        let thumb_double_click_app = profile.thumb_double_click_app;
        let load_full_res_on_zoom = profile.load_full_res_on_zoom;
        let swipe_navigation_enabled = profile.swipe_navigation_enabled;
        let auto_check_updates = profile.auto_check_updates;
        let last_update_check_unix = profile.last_update_check_unix;
        let associated_extensions = profile.associated_extensions.clone();
        let section_open_states = profile.section_open_states.clone();
        let store_culling_data_in_working_folder = profile.store_culling_data_in_working_folder;
        let sort_mode = profile.sort_mode;
        let grouping_mode = profile.grouping_mode;
        let grouping_burst_gap_ms = profile.grouping_burst_gap_ms.clamp(50, 60000);
        let grouping_pick_sharpest = profile.grouping_pick_sharpest;
        let grouping_pick_count = profile.grouping_pick_count.clamp(1, 10);
        let grouping_sensitivity = profile.grouping_sensitivity;
        let grouping_custom_thresh = profile.grouping_custom_thresh.clamp(0.75, 0.98);
        let grouping_include_ungrouped = profile.grouping_include_ungrouped;
        let export_settings = profile.export_settings.clone();

        let initial_raw_view_mode = profile.raw_view_mode;
        pipeline.set_raw_scale_pct(initial_raw_view_mode.scale_pct());
        let (dir_tree_tx, dir_tree_rx) = crossbeam_channel::unbounded();
        let (drive_roots_tx, drive_roots_rx) = crossbeam_channel::unbounded();
        let mut app = Self {
            app_paths,
            cache_cleanup_tx,
            cache_cleanup_rx,
            pipeline,
            video_playback,
            video_generation: 0,
            active_video_path: None,
            video_texture: None,
            video_duration: None,
            video_playing: false,
            gpu_uploader,
            gpu_summary,
            max_gpu_dim,
            _instance_guard: instance_guard,
            freeze_watchdog: crate::logging::FreezeWatchdog::start(
                crate::logging::LogDirs::ensure(
                    rawsuite_pick_io::persistence::user_profile_path()
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new(".")),
                )
                .freezes_dir,
                "RawSuite: Pick",
                env!("CARGO_PKG_VERSION"),
                crate::logging::FREEZE_THRESHOLD,
            ),
            wgpu_render_state: cc.wgpu_render_state.clone(),
            lan_share: None,
            lan_share_renderer: None,
            lan_share_status: String::new(),
            lan_share_dirty: false,
            ipc_rx,
            system_tray,
            show_splash,
            splash_started_at: Instant::now(),
            splash_logo,
            icons: icon_set,
            tabs: Vec::new(),
            active_tab_idx: 0,
            next_tab_id: 1,
            thumb_epoch: 1,
            scan_tx,
            scan_rx,
            profile,
            profile_dirty: false,
            last_profile_save: Instant::now(),
            view_mode,
            auto_advance,
            show_tab_bar,
            show_top_toolbar,
            show_filmstrip,
            show_action_dock,
            show_inspector,
            show_folder_tree,
            show_focus_point,
            subject_tracking_zoom,
            inspector_width,
            folder_tree_width,
            dir_tree_cache: HashMap::new(),
            dir_tree_pending: HashSet::new(),
            pending_open_folder: None,
            sibling_count_folder: None,
            sibling_count_entered_at: None,
            sibling_count_triggered_for: None,
            dir_tree_tx,
            dir_tree_rx,
            cached_drive_roots: Vec::new(),
            cached_drive_roots_at: None,
            drive_roots_pending: false,
            drive_roots_tx,
            drive_roots_rx,
            scroll_folder_tree_to_active: true,
            filmstrip_height,
            last_filmstrip_step_w: 0.0,
            is_fullscreen: start_fullscreen,
            pending_startup_fullscreen: start_fullscreen,
            fullscreen_panels,
            fullscreen_panels_by_screen,
            in_lan_share_pass: false,
            active_fullscreen_screen_key: None,
            show_help_modal: false,
            show_about_modal: false,
            show_preferences_modal: false,
            explorer_context_menu_enabled: None,
            associated_extensions,
            auto_check_updates,
            last_update_check_unix,
            update_check_started: false,
            update_busy: false,
            update_rx: None,
            update_status: String::new(),
            update_available: None,
            egui_ctx: cc.egui_ctx.clone(),
            show_export_modal: false,
            is_exporting: false,
            export_total: 0,
            export_done: 0,
            export_errors: 0,
            export_remaining: 0,
            export_started_at: None,
            show_close_during_export_modal: false,
            exit_after_export: false,
            allow_close_with_active_export: false,
            export_tx,
            export_rx,
            prefs_tab: PrefsTab::Workspace,
            shortcut_settings: shortcuts_ui::ShortcutSettingsState::default(),
            rawsuite_develop_path_buf,
            rawsuite_starstacker_path_buf,
            lightroom_path_buf,
            gimp_path_buf,
            thumb_double_click_app,
            section_open_states,
            store_culling_data_in_working_folder,
            export_settings,
            zoom: 1.0,
            pan_norm: Vec2::ZERO,
            minimap_collapsed: false,
            fit_mode: true,
            pending_zoom_100: None,
            last_viewport_size: Vec2::new(1000.0, 700.0),
            swipe_accum_x: 0.0,
            swipe_triggered: false,
            last_wheel_swipe_at: Instant::now(),
            swipe_navigation_enabled,
            full_raw_demosaic: initial_raw_view_mode.is_raw(),
            load_full_res_on_zoom,
            inspection: InspectionSettings {
                checkerboard_alpha: true,
                ..Default::default()
            },
            thumbs_loaded_for_tab: HashSet::new(),
            last_thumb_load_ms: 0.0,
            avg_thumb_load_ms: 0.0,
            main_is_loading: false,
            main_load_started_at: Instant::now(),
            last_main_load_ms: 0.0,
            thumb_textures: LruCache::new(NonZeroUsize::new(UI_THUMB_TEX_CAP).expect("non-zero")),
            pending_thumb_frames: HashMap::new(),
            current_frame: None,
            compare_frame: None,
            pinned_compare_path: None,
            pinned_compare_focus: None,
            multi_compare_pins: Vec::new(),
            multi_compare_frames: HashMap::new(),
            multi_compare_splits: Vec::new(),
            active_decode_error: None,
            scroll_filmstrip_to_selected: false,
            pending_trash_modal: None,
            active_trash_job: None,
            active_tool_job: None,
            sort_mode,
            grouping_mode,
            grouping_burst_gap_ms,
            grouping_pick_sharpest,
            grouping_pick_count,
            similarity_sensitivity: grouping_sensitivity,
            similarity_custom_thresh: grouping_custom_thresh,
            include_ungrouped_in_picks: grouping_include_ungrouped,
            external_app_launch: None,
            last_folder_watch: Instant::now(),
            folder_watch_in_flight: false,
            file_clipboard: None,
            toast: None,
        };

        let base_entries: Vec<(PathBuf, Option<String>)> = if !saved_folders.is_empty() {
            saved_folders
                .into_iter()
                .zip(saved_files)
                .collect()
        } else if initial_folders.is_empty() {
            default_test_images_folder()
                .into_iter()
                .map(|p| (p, None))
                .collect()
        } else {
            Vec::new()
        };

        if base_entries.is_empty() && initial_folders.is_empty() {
            let id = app.alloc_tab_id();
            let mut tab = FolderTab::new(id, None);
            tab.sort_mode = app.sort_mode;
            app.tabs.push(tab);
        } else {
            let defer_background_scans = !initial_folders.is_empty();
            for (folder, saved_file) in base_entries {
                if defer_background_scans {
                    let id = app.alloc_tab_id();
                    let mut tab = FolderTab::new(id, Some(folder));
                    tab.sort_mode = app.sort_mode;
                    tab.pending_select_file = saved_file;
                    tab.needs_scan = true;
                    app.tabs.push(tab);
                } else {
                    app.open_path_tab(folder, false, cc.egui_ctx.clone());
                    if let Some(fname) = saved_file
                        && let Some(last_tab) = app.tabs.last_mut()
                        && last_tab.pending_select_file.is_none()
                    {
                        last_tab.pending_select_file = Some(fname);
                    }
                }
            }
            if !app.tabs.is_empty() && !defer_background_scans {
                let idx = saved_active_idx.min(app.tabs.len() - 1);
                app.activate_tab(idx);
            }
            for path in initial_folders {
                app.open_path_tab(path, true, cc.egui_ctx.clone());
            }
        }

        app
    }

    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn tab(&self) -> &FolderTab {
        &self.tabs[self.active_tab_idx]
    }

    fn tab_mut(&mut self) -> &mut FolderTab {
        &mut self.tabs[self.active_tab_idx]
    }

    fn desired_main_tier(&self) -> DecodeTier {
        use rawsuite_pick_io::persistence::{RawViewMode, RawZoomMode};
        let is_zoomed = !self.fit_mode && self.zoom >= 1.15;
        if is_zoomed {
            match self.profile.raw_zoom_mode {
                RawZoomMode::EmbeddedFullRes => return DecodeTier::FullRes,
                RawZoomMode::Raw100Gpu => return DecodeTier::FullRaw,
                RawZoomMode::Disabled => {}
            }
        }
        match self.profile.raw_view_mode {
            RawViewMode::QuickLook => DecodeTier::Preview,
            RawViewMode::Raw25 | RawViewMode::Raw50 => DecodeTier::FullRaw,
        }
    }

    fn desired_raw_scale_pct(&self) -> u8 {
        use rawsuite_pick_io::persistence::RawZoomMode;
        let is_zoomed = !self.fit_mode && self.zoom >= 1.15;
        if is_zoomed && self.profile.raw_zoom_mode == RawZoomMode::Raw100Gpu {
            100
        } else {
            self.profile.raw_view_mode.scale_pct()
        }
    }

    fn memory_stats(&self) -> MemoryBudgetStats {
        MemoryBudgetStats {
            thumb_ram_bytes: self.pipeline.thumb_ram_bytes(),
            thumb_ram_cap_bytes: MAX_THUMB_RAM_BYTES,
            main_ram_bytes: self.pipeline.main_ram_bytes(),
            main_ram_cap_bytes: MAX_MAIN_RAM_BYTES,
            vram_main_bytes: self
                .gpu_uploader
                .as_ref()
                .map(|u| u.current_vram_bytes())
                .unwrap_or(0),
            vram_main_cap_bytes: MAX_MAIN_VRAM_BYTES,
            ui_thumb_tex_count: self.thumb_textures.len(),
            ui_thumb_tex_cap: UI_THUMB_TEX_CAP,
        }
    }

    fn open_path_tab(&mut self, path: PathBuf, activate: bool, ctx: egui::Context) {
        if path.is_file() {
            let file_name = path.file_name().map(|n| n.to_string_lossy().to_string());
            if let Some(parent) = path.parent() {
                self.open_folder_tab_with_file(parent.to_path_buf(), file_name, activate, ctx);
            }
        } else if path.is_dir() {
            self.open_folder_tab_with_file(path, None, activate, ctx);
        }
    }

    fn open_folder_tab(&mut self, folder: PathBuf, activate: bool, ctx: egui::Context) {
        self.open_folder_tab_with_file(folder, None, activate, ctx);
    }

    fn open_folder_tab_with_file(
        &mut self,
        folder: PathBuf,
        preferred_file: Option<String>,
        activate: bool,
        ctx: egui::Context,
    ) {
        if activate {
            self.scroll_folder_tree_to_active = true;
        }
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            t.folder
                .as_ref()
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()) == canonical)
                .unwrap_or(false)
        }) {
            if let Some(fname) = preferred_file {
                let tab = &mut self.tabs[existing_idx];
                if tab.is_scanning || tab.needs_scan {
                    tab.pending_select_file = Some(fname);
                } else {
                    // Check whether the file is already known in this tab.
                    let in_all = tab
                        .all_entries
                        .iter()
                        .position(|e| e.file_name.eq_ignore_ascii_case(&fname));
                    if let Some(entry_idx) = in_all {
                        // Ensure active filters / search / collapsed stacks don't hide it.
                        let in_vis = tab
                            .visible_indices
                            .iter()
                            .any(|&i| tab.all_entries[i].file_name.eq_ignore_ascii_case(&fname));
                        if !in_vis {
                            tab.filter_mode = FilterMode::All;
                            tab.search_query.clear();
                            if tab.stack_groups
                                && let Some(g) = &tab.grouping_result
                                && let Some(a) = g.assignments.get(&tab.all_entries[entry_idx].path)
                            {
                                tab.expanded_stacks.insert(a.group_id);
                            }
                        }
                        tab.rebuild_visible_list(Some(&fname));
                        tab.clear_multi_selection_to_current();
                        if existing_idx == self.active_tab_idx && !activate {
                            self.scroll_filmstrip_to_selected = true;
                            self.trigger_current_decode();
                        }
                    } else {
                        // Newly created file not scanned yet — remember it and trigger a refresh.
                        tab.pending_select_file = Some(fname);
                        self.last_folder_watch = Instant::now() - Duration::from_secs(10);
                    }
                }
            }
            if activate {
                self.activate_tab(existing_idx);
            }
            return;
        }

        // Reuse empty initial placeholder tab if present.
        let target_idx = if self.tabs.len() == 1
            && self.tabs[0].folder.is_none()
            && self.tabs[0].all_entries.is_empty()
        {
            0
        } else {
            let id = self.alloc_tab_id();
            let mut tab = FolderTab::new(id, Some(folder.clone()));
            tab.sort_mode = self.sort_mode;
            self.tabs.push(tab);
            self.tabs.len() - 1
        };

        self.tabs[target_idx].pending_select_file = preferred_file;
        self.start_scan_in_tab(target_idx, folder, ctx);
        if activate {
            self.activate_tab(target_idx);
        }
    }

    fn open_folder_in_active_tab(&mut self, folder: PathBuf, ctx: egui::Context) {
        self.scroll_folder_tree_to_active = true;
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            t.folder
                .as_ref()
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()) == canonical)
                .unwrap_or(false)
        })
            && existing_idx != self.active_tab_idx {
                self.activate_tab(existing_idx);
                return;
            }
        let idx = self.active_tab_idx;
        self.flush_tab_session(idx);
        self.start_scan_in_tab(idx, folder, ctx);
        self.activate_tab(idx);
    }

    fn start_scan_in_tab(&mut self, tab_idx: usize, folder: PathBuf, ctx: egui::Context) {
        self.start_scan_in_tab_with_history(tab_idx, folder, ctx, true);
    }

    fn start_scan_in_tab_with_history(
        &mut self,
        tab_idx: usize,
        folder: PathBuf,
        ctx: egui::Context,
        record_history: bool,
    ) {
        let recursive = self.tabs[tab_idx].recursive_scan;
        let tab_id = self.tabs[tab_idx].id;
        let title = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| folder.to_string_lossy().to_string());

        let tab = &mut self.tabs[tab_idx];
        let keep_sel = tab.pending_select_file.clone().or_else(|| {
            if !record_history {
                tab.selected_entry().map(|e| e.file_name.clone())
            } else {
                None
            }
        });
        tab.title = title;
        tab.folder = Some(folder.clone());
        if record_history {
            tab.folder_history.push(folder.clone());
        }
        tab.is_scanning = true;
        tab.pending_select_file = keep_sel;
        tab.all_entries.clear();
        tab.visible_indices.clear();
        tab.duplicate_paths.clear();
        tab.grouping_result = None;
        tab.stack_groups = false;
        tab.expanded_stacks.clear();
        tab.selected_visible_pos = 0;

        let tx = self.scan_tx.clone();
        std::thread::Builder::new()
            .name(format!("sc-folder-scan-{tab_id}"))
            .spawn(move || {
                let t0 = Instant::now();
                let entries = scan_folder_fast(&folder, recursive);
                let _ = tx.send(ScanResultMsg::Finished {
                    tab_id,
                    folder,
                    entries,
                    elapsed_ms: t0.elapsed().as_secs_f32() * 1000.0,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    fn activate_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.flush_tab_session(self.active_tab_idx);
        self.active_tab_idx = idx;
        if self.tabs[idx].needs_scan
            && let Some(folder) = self.tabs[idx].folder.clone()
        {
            self.tabs[idx].needs_scan = false;
            self.start_scan_in_tab(idx, folder, self.egui_ctx.clone());
        }
        self.pending_thumb_frames.clear();
        self.thumbs_loaded_for_tab.clear();
        self.current_frame = None;
        self.active_decode_error = None;
        self.main_is_loading = false;
        self.profile_dirty = true;
        self.reset_viewport_zoom();
        self.scroll_filmstrip_to_selected = true;
        self.scroll_folder_tree_to_active = true;
        self.thumb_epoch = self.pipeline.reset_active_queues();

        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[idx]
            .visible_indices
            .iter()
            .enumerate()
            .filter_map(|(vis_idx, &entry_idx)| {
                let e = self.tabs[idx].all_entries.get(entry_idx)?;
                (!e.is_video).then(|| (vis_idx, e.path.clone(), e.fingerprint()))
            })
            .collect();
        self.pipeline
            .enqueue_thumbnails(self.thumb_epoch, &thumb_items);

        let tab_id = self.tabs[idx].id;
        let missing_exif: Vec<(PathBuf, bool)> = self.tabs[idx]
            .all_entries
            .iter()
            .filter(|e| !e.exif_loaded)
            .map(|e| (e.path.clone(), e.is_raw))
            .collect();
        self.pipeline.enqueue_exif_batches(tab_id, missing_exif);

        self.trigger_current_decode();
    }

    fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 {
            return;
        }
        self.flush_tab_session(idx);
        self.tabs.remove(idx);
        let next_idx = self.active_tab_idx.min(self.tabs.len() - 1);
        self.activate_tab(next_idx);
    }

    fn poll_lan_share(&mut self, desktop_ctx: &egui::Context) {
        let Some(mut server) = self.lan_share.take() else {
            self.lan_share_renderer = None;
            return;
        };
        if self.show_splash {
            self.lan_share = Some(server);
            return;
        }
        let Some(render_state) = self.wgpu_render_state.clone() else {
            self.lan_share = Some(server);
            return;
        };

        let mut remote = self.lan_share_renderer.take().unwrap_or_else(|| {
            lan_share::LanShareRenderer::new(
                &render_state,
                lan_share::DEFAULT_REMOTE_WIDTH,
                lan_share::DEFAULT_REMOTE_HEIGHT,
            )
        });

        let raw_events = server.drain_events();
        let has_events = !raw_events.is_empty();
        let (egui_events, resize) =
            lan_share::convert_remote_events(&raw_events, &mut remote.modifiers);
        if let Some([w, h]) = resize
            && remote.resize_if_needed(&render_state.device, w, h)
        {
            self.lan_share_dirty = true;
        }

        let elapsed = remote.last_rendered_at.elapsed();
        let should_render = (has_events || self.lan_share_dirty)
            && elapsed >= Duration::from_millis(16)
            || elapsed >= Duration::from_millis(400);

        if should_render {
            let prev_fullscreen = self.is_fullscreen;
            self.is_fullscreen = true;
            std::mem::swap(&mut self.icons, &mut remote.icons);
            std::mem::swap(&mut self.splash_logo, &mut remote.splash_logo);

            let mut raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(remote.width as f32, remote.height as f32),
                )),
                events: egui_events,
                ..Default::default()
            };
            raw_input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(1.0),
                    ..Default::default()
                },
            );

            let remote_ctx = remote.ctx.clone();
            let remote_vp = Vec2::new(remote.width as f32, remote.height as f32);
            let prev_in_lan_share = self.in_lan_share_pass;
            self.in_lan_share_pass = true;
            let full_output = remote_ctx.run_ui(raw_input, |ui| {
                let mut actual_vp = remote_vp;
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(Color32::from_rgb(10, 13, 20)))
                    .show(ui, |ui| match self.view_mode {
                        ViewMode::Loupe | ViewMode::Compare | ViewMode::MultiCompare => {
                            actual_vp = self.render_loupe_or_compare(ui);
                        }
                        ViewMode::Grid => {
                            actual_vp = ui.available_size();
                            self.render_grid_view(ui);
                        }
                    });
                self.render_fullscreen_overlays(&remote_ctx);
                self.handle_keyboard(&remote_ctx, actual_vp);
            });
            self.in_lan_share_pass = prev_in_lan_share;

            std::mem::swap(&mut self.splash_logo, &mut remote.splash_logo);
            std::mem::swap(&mut self.icons, &mut remote.icons);
            self.is_fullscreen = prev_fullscreen;

            remote.render_and_submit(&render_state.device, &render_state.queue, full_output, &server);
            remote.last_rendered_at = Instant::now();
            self.lan_share_dirty = false;
        }

        desktop_ctx.request_repaint_after(Duration::from_millis(if has_events { 16 } else { 50 }));
        self.lan_share_renderer = Some(remote);
        self.lan_share = Some(server);
    }

    fn poll_sibling_folder_counts(&mut self, ctx: &egui::Context) {
        const SIBLING_COUNT_DELAY: Duration = Duration::from_secs(5);
        let active = self.tab().folder.clone();
        if active != self.sibling_count_folder {
            self.sibling_count_folder = active.clone();
            self.sibling_count_entered_at = active.as_ref().map(|_| Instant::now());
            self.sibling_count_triggered_for = None;
            if let Some(dir) = &active {
                if !self.dir_tree_cache.contains_key(dir) {
                    self.enqueue_dir_info(dir, ctx);
                }
                if let Some(parent) = dir.parent()
                    && !self.dir_tree_cache.contains_key(parent)
                {
                    self.enqueue_dir_info(parent, ctx);
                }
            }
            return;
        }
        let Some(folder) = active else {
            return;
        };
        if self.sibling_count_triggered_for.as_deref() == Some(folder.as_path()) {
            return;
        }
        let Some(entered_at) = self.sibling_count_entered_at else {
            return;
        };
        let elapsed = entered_at.elapsed();
        if elapsed < SIBLING_COUNT_DELAY {
            ctx.request_repaint_after(SIBLING_COUNT_DELAY - elapsed);
            return;
        }
        let Some(parent) = folder.parent() else {
            self.sibling_count_triggered_for = Some(folder);
            return;
        };
        let Some((siblings, _)) = self.dir_tree_cache.get(parent).cloned() else {
            self.enqueue_dir_info(parent, ctx);
            return;
        };
        self.sibling_count_triggered_for = Some(folder);
        for sib in siblings {
            if !self.dir_tree_cache.contains_key(&sib) {
                self.enqueue_dir_info(&sib, ctx);
            }
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        let mut auto_open_dir: Option<PathBuf> = None;
        for (dir, subdirs, photo_count) in self.dir_tree_rx.try_iter() {
            self.dir_tree_pending.remove(&dir);
            if self.pending_open_folder.as_ref() == Some(&dir) {
                self.pending_open_folder = None;
                if photo_count > 0 {
                    auto_open_dir = Some(dir.clone());
                }
            }
            self.dir_tree_cache.insert(dir, (subdirs, photo_count));
        }
        if let Some(dir) = auto_open_dir {
            self.open_folder_in_active_tab(dir, ctx.clone());
        }
        self.poll_sibling_folder_counts(ctx);
        for roots in self.drive_roots_rx.try_iter() {
            self.drive_roots_pending = false;
            self.cached_drive_roots = roots;
            self.cached_drive_roots_at = Some(Instant::now());
        }
        if let Some(video) = &self.video_playback {
            for status in video.poll_status() {
                match status {
                    video::VideoStatus::Ready {
                        generation,
                        duration,
                    } if generation == self.video_generation => {
                        self.video_duration = duration;
                        self.main_is_loading = false;
                        self.active_decode_error = None;
                    }
                    video::VideoStatus::Failed {
                        generation,
                        message,
                    } if generation == self.video_generation => {
                        self.video_playing = false;
                        self.main_is_loading = false;
                        if let Some(path) = self.active_video_path.clone() {
                            self.active_decode_error = Some((path, message));
                        }
                    }
                    video::VideoStatus::Ended { generation }
                        if generation == self.video_generation =>
                    {
                        self.video_playing = false;
                        self.main_is_loading = false;
                    }
                    _ => {}
                }
            }
            for video_frame in video.poll_frames() {
                if video_frame.generation != self.video_generation {
                    continue;
                }
                let frame = video_frame.frame;
                let color_image = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                if let Some(texture) = &mut self.video_texture {
                    texture.set(color_image, egui::TextureOptions::LINEAR);
                } else {
                    self.video_texture = Some(ctx.load_texture(
                        "rawsuite_pick_video_frame",
                        color_image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                self.current_frame = Some(frame);
                self.main_is_loading = false;
            }
        }

        // Handle IPC commands from secondary launches (single-instance forwarding).
        if let Some(rx) = &self.ipc_rx {
            let cmds: Vec<IpcCommand> = rx.try_iter().collect();
            for cmd in cmds {
                match cmd {
                    IpcCommand::Focus => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    IpcCommand::OpenFolders(folders) => {
                        self.show_splash = false;
                        for f in folders {
                            self.open_path_tab(f, true, ctx.clone());
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
            }
        }

        // Handle drag-and-drop folders/files onto window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|df| df.path().to_path_buf())
                .collect()
        });
        for path in dropped {
            self.open_path_tab(path, true, ctx.clone());
        }

        // Folder scan completions
        while let Ok(msg) = self.scan_rx.try_recv() {
            match msg {
                ScanResultMsg::Finished {
                    tab_id,
                    folder,
                    mut entries,
                    elapsed_ms,
                } => {
                    let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    if self.tabs[tab_pos].folder.as_ref() != Some(&folder) {
                        continue;
                    }
                    self.tabs[tab_pos].is_scanning = false;
                    let session = load_folder_session_with_mode(
                        &self.app_paths,
                        &folder,
                        self.store_culling_data_in_working_folder,
                    );
                    apply_session_to_entries(&session, &mut entries);
                    self.tabs[tab_pos].trash_history = session.trash_history;
                    sort_entries(&mut entries, self.tabs[tab_pos].sort_mode);

                    let ai_cache = load_folder_ai_cache_with_mode(
                        &self.app_paths,
                        &folder,
                        self.store_culling_data_in_working_folder,
                    );
                    if let Some(mut saved_grouping) = ai_cache.last_grouping {
                        let valid_paths: HashSet<PathBuf> =
                            entries.iter().map(|e| e.path.clone()).collect();
                        saved_grouping.retain_existing_paths(&valid_paths);
                        if !saved_grouping.groups.is_empty() {
                            self.tabs[tab_pos].grouping_result = Some(saved_grouping);
                            self.tabs[tab_pos].stack_groups = true;
                        }
                    }

                    let restore_name = self.tabs[tab_pos].pending_select_file.take();
                    self.tabs[tab_pos].all_entries = entries;
                    self.tabs[tab_pos].rebuild_visible_list(restore_name.as_deref());

                    if tab_pos == self.active_tab_idx {
                        self.thumbs_loaded_for_tab.clear();
                        self.profile_dirty = true;
                        self.scroll_filmstrip_to_selected = true;
                        self.thumb_epoch = self.pipeline.reset_active_queues();
                        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[tab_pos]
                            .visible_indices
                            .iter()
                            .enumerate()
                            .filter_map(|(vis_idx, &entry_idx)| {
                                let e = self.tabs[tab_pos].all_entries.get(entry_idx)?;
                                (!e.is_video).then(|| (vis_idx, e.path.clone(), e.fingerprint()))
                            })
                            .collect();
                        self.pipeline
                            .enqueue_thumbnails(self.thumb_epoch, &thumb_items);

                        let exif_items: Vec<(PathBuf, bool)> = self.tabs[tab_pos]
                            .all_entries
                            .iter()
                            .map(|e| (e.path.clone(), e.is_raw))
                            .collect();
                        self.pipeline.enqueue_exif_batches(tab_id, exif_items);

                        self.trigger_current_decode();
                        self.set_toast(
                            format!(
                                "Indexed {} images in {:.0} ms",
                                self.tabs[tab_pos].all_entries.len(),
                                elapsed_ms
                            ),
                            false,
                        );
                    }
                }
                ScanResultMsg::FolderRefresh {
                    tab_id,
                    folder,
                    entries: scanned_entries,
                } => {
                    self.folder_watch_in_flight = false;
                    let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    if self.tabs[tab_pos].folder.as_ref() != Some(&folder)
                        || self.tabs[tab_pos].is_scanning
                    {
                        continue;
                    }

                    let old_paths: HashSet<PathBuf> = self.tabs[tab_pos]
                        .all_entries
                        .iter()
                        .map(|e| e.path.clone())
                        .collect();
                    let new_paths: HashSet<PathBuf> =
                        scanned_entries.iter().map(|e| e.path.clone()).collect();

                    if old_paths == new_paths {
                        continue;
                    }

                    let added_count = new_paths.difference(&old_paths).count();
                    let removed_count = old_paths.difference(&new_paths).count();

                    let prev_selected_name = self.tabs[tab_pos]
                        .selected_entry()
                        .map(|e| e.file_name.clone());
                    let prev_selected_path =
                        self.tabs[tab_pos].selected_entry().map(|e| e.path.clone());

                    let mut next_id = self.tabs[tab_pos]
                        .all_entries
                        .iter()
                        .map(|e| e.id)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    let mut existing_map: HashMap<PathBuf, ImageEntry> = self.tabs[tab_pos]
                        .all_entries
                        .drain(..)
                        .map(|e| (e.path.clone(), e))
                        .collect();

                    let session = load_folder_session_with_mode(
                        &self.app_paths,
                        &folder,
                        self.store_culling_data_in_working_folder,
                    );
                    let mut new_only: Vec<ImageEntry> = Vec::new();
                    let mut merged: Vec<ImageEntry> = Vec::with_capacity(scanned_entries.len());

                    for mut entry in scanned_entries {
                        if let Some(old_entry) = existing_map.remove(&entry.path) {
                            merged.push(old_entry);
                        } else {
                            // Assign a globally unique id within this tab so egui
                            // widget IDs never collide with existing cards (which
                            // otherwise steals mouse clicks on newly added files).
                            entry.id = next_id;
                            next_id = next_id.saturating_add(1);
                            new_only.push(entry);
                        }
                    }

                    if !new_only.is_empty() {
                        apply_session_to_entries(&session, &mut new_only);
                    }
                    let new_exif: Vec<(PathBuf, bool)> = new_only
                        .iter()
                        .map(|e| (e.path.clone(), e.is_raw))
                        .collect();
                    merged.extend(new_only);

                    sort_entries(&mut merged, self.tabs[tab_pos].sort_mode);
                    self.tabs[tab_pos].all_entries = merged;
                    self.tabs[tab_pos]
                        .duplicate_paths
                        .retain(|p| new_paths.contains(p));
                    let pending_name = self.tabs[tab_pos].pending_select_file.take();
                    let target_name = pending_name.as_deref().or(prev_selected_name.as_deref());
                    self.tabs[tab_pos].rebuild_visible_list(target_name);
                    if pending_name.is_some() {
                        self.tabs[tab_pos].clear_multi_selection_to_current();
                        self.scroll_filmstrip_to_selected = true;
                    }

                    if tab_pos == self.active_tab_idx {
                        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[tab_pos]
                            .visible_indices
                            .iter()
                            .enumerate()
                            .filter_map(|(vis_idx, &entry_idx)| {
                                let e = self.tabs[tab_pos].all_entries.get(entry_idx)?;
                                if !e.is_video && !old_paths.contains(&e.path) {
                                    Some((vis_idx, e.path.clone(), e.fingerprint()))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if !thumb_items.is_empty() {
                            self.pipeline
                                .enqueue_thumbnails(self.thumb_epoch, &thumb_items);
                        }
                        if !new_exif.is_empty() {
                            self.pipeline.enqueue_exif_batches(tab_id, new_exif);
                        }
                        let cur_sel_path =
                            self.tabs[tab_pos].selected_entry().map(|e| e.path.clone());
                        if cur_sel_path != prev_selected_path {
                            self.trigger_current_decode();
                        }
                        self.set_toast(
                            format!(
                                "Folder updated (+{added_count} added, -{removed_count} removed)"
                            ),
                            false,
                        );
                    }
                }
            }
        }

        // Periodic background folder watch for added/deleted files
        if !self.folder_watch_in_flight
            && self.active_trash_job.is_none()
            && self.last_folder_watch.elapsed() >= Duration::from_secs(2)
            && let Some(tab) = self.tabs.get(self.active_tab_idx)
                && !tab.is_scanning
                    && let Some(folder) = tab.folder.clone() {
                        self.last_folder_watch = Instant::now();
                        self.folder_watch_in_flight = true;
                        let tab_id = tab.id;
                        let recursive = tab.recursive_scan;
                        let tx = self.scan_tx.clone();
                        let ctx_clone = ctx.clone();
                        std::thread::Builder::new()
                            .name(format!("sc-folder-watch-{tab_id}"))
                            .spawn(move || {
                                let entries = scan_folder_fast(&folder, recursive);
                                let _ = tx.send(ScanResultMsg::FolderRefresh {
                                    tab_id,
                                    folder,
                                    entries,
                                });
                                ctx_clone.request_repaint();
                            })
                            .ok();
                    }

        // Update external-app launch loading state
        if let Some(launch) = &mut self.external_app_launch {
            let elapsed = launch.started_at.elapsed();
            let exited_early = launch
                .child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
            if (exited_early && elapsed >= Duration::from_millis(600))
                || elapsed >= Duration::from_secs(3)
            {
                self.external_app_launch = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        for event in self.pipeline.poll_events() {
            match event {
                PipelineEvent::ThumbnailReady(frame) => {
                    self.thumbs_loaded_for_tab.insert(frame.path.clone());
                    self.last_thumb_load_ms = frame.decode_ms;
                    self.avg_thumb_load_ms = if self.avg_thumb_load_ms <= 0.01 {
                        frame.decode_ms
                    } else {
                        self.avg_thumb_load_ms * 0.85 + frame.decode_ms * 0.15
                    };
                    self.pending_thumb_frames.insert(frame.path.clone(), frame);
                }
                PipelineEvent::MainFrameReady {
                    generation: _,
                    frame,
                } => {
                    if let Some(uploader) = &self.gpu_uploader
                        && frame.tier != DecodeTier::Thumbnail {
                            uploader.enqueue_upload(
                                GpuImageKey {
                                    path: frame.path.clone(),
                                    width: frame.width,
                                    height: frame.height,
                                    is_preview_fallback: false,
                                },
                                Arc::clone(&frame.rgba),
                            );
                        }
                    if let Some(sel) = self.tab().selected_entry()
                        && sel.path == frame.path {
                            let should_replace = self.current_frame.as_ref().is_none_or(|cur| {
                                cur.path != frame.path || frame.tier >= cur.tier
                            });
                            if should_replace {
                                self.last_main_load_ms = frame.decode_ms;
                                if frame.tier >= self.desired_main_tier() {
                                    self.main_is_loading = false;
                                }
                                self.current_frame = Some(frame.clone());
                                self.active_decode_error = None;
                                if let Some((pending_path, vp_size)) = self.pending_zoom_100.clone()
                                    && pending_path == frame.path
                                    && frame.tier >= self.zoom_target_tier()
                                {
                                    self.pending_zoom_100 = None;
                                    self.apply_100_percent_zoom(vp_size);
                                } else if !self.fit_mode && self.subject_tracking_zoom {
                                    self.center_pan_on_focus_point(self.last_viewport_size);
                                }
                            }
                        }
                    if self.multi_compare_pins.iter().any(|(p, _)| p == &frame.path) {
                        let should_replace = self
                            .multi_compare_frames
                            .get(&frame.path)
                            .is_none_or(|cur| frame.tier >= cur.tier);
                        if should_replace {
                            self.multi_compare_frames.insert(frame.path.clone(), frame.clone());
                        }
                    }
                    if let Some(pin) = &self.pinned_compare_path
                        && *pin == frame.path {
                            let should_replace = self.compare_frame.as_ref().is_none_or(|cur| {
                                cur.path != frame.path || frame.tier >= cur.tier
                            });
                            if should_replace {
                                self.compare_frame = Some(frame);
                            }
                        }
                }
                PipelineEvent::MainFrameError {
                    generation: _,
                    path,
                    tier: _,
                    error,
                } => {
                    if self.tab().selected_entry().is_some_and(|e| e.path == path) {
                        self.main_is_loading = false;
                        self.active_decode_error = Some((path, error));
                    }
                }
                PipelineEvent::ExifReady { tab_id, updates } => {
                    let mut retrigger_active_decode = false;
                    let active_tab_id = self.tabs[self.active_tab_idx].id;
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        let prev_selected_name = tab.selected_entry().map(|e| e.file_name.clone());
                        let prev_selected_path = tab.selected_entry().map(|e| e.path.clone());
                        let map: HashMap<PathBuf, rawsuite_pick_core::model::ExifSummary> =
                            updates.into_iter().collect();
                        for entry in &mut tab.all_entries {
                            if let Some(exif) = map.get(&entry.path) {
                                entry.exif = exif.clone();
                                entry.exif_loaded = true;
                            }
                        }
                        let prev_selected_pos = tab.selected_visible_pos;
                        if tab.sort_mode == SortMode::CaptureTime
                            && tab.all_entries.iter().all(|e| e.exif_loaded)
                        {
                            sort_entries(&mut tab.all_entries, tab.sort_mode);
                            tab.rebuild_visible_list(prev_selected_name.as_deref());
                            if tab.id == active_tab_id {
                                if tab.selected_visible_pos != prev_selected_pos {
                                    self.scroll_filmstrip_to_selected = true;
                                }
                                let cur_selected_path =
                                    tab.selected_entry().map(|e| e.path.clone());
                                retrigger_active_decode = cur_selected_path != prev_selected_path;
                            }
                        }
                    }
                    if retrigger_active_decode {
                        self.trigger_current_decode();
                    }
                }
            }
        }

        // Upload a bounded budget of thumbnails to GPU per frame.
        if !self.pending_thumb_frames.is_empty() {
            let mut uploaded = 0usize;
            let keys: Vec<PathBuf> = self
                .pending_thumb_frames
                .keys()
                .take(MAX_GPU_THUMB_UPLOADS_PER_FRAME)
                .cloned()
                .collect();
            for key in keys {
                if let Some(frame) = self.pending_thumb_frames.remove(&key) {
                    let color_img = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    let handle = ctx.load_texture(
                        format!("thumb:{}", key.display()),
                        color_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumb_textures.put(key, handle);
                    uploaded += 1;
                }
            }
            if uploaded > 0 && !self.pending_thumb_frames.is_empty() {
                ctx.request_repaint();
            }
        }

        if self.tab().session_dirty
            && self.tab().last_session_save.elapsed() > Duration::from_secs(2)
        {
            self.flush_tab_session(self.active_tab_idx);
        }

        if let Some(job) = &self.active_tool_job {
            if let Ok(msg) = job.rx.try_recv() {
                self.active_tool_job = None;
                self.handle_tool_result(msg);
            } else {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }

        while let Ok(res) = self.export_rx.try_recv() {
            if self.export_remaining > 0 {
                self.export_remaining -= 1;
            }
            if let Some(err) = res.error {
                self.export_errors += 1;
                if self.export_total <= 1 {
                    self.set_toast(err, true);
                } else {
                    tracing::warn!("Export failed for {}: {err}", res.out_path.display());
                }
            } else {
                self.export_done += 1;
                // Invalidate any partial thumbnail decoded while the export was still writing.
                self.thumb_textures.pop(&res.out_path);
                self.thumbs_loaded_for_tab.remove(&res.out_path);
                if let Some((vis_idx, fp)) = {
                    let tab = self.tab();
                    tab.visible_indices
                        .iter()
                        .enumerate()
                        .find_map(|(vi, &ei)| {
                            let e = tab.all_entries.get(ei)?;
                            (e.path == res.out_path).then(|| (vi, e.fingerprint()))
                        })
                } {
                    self.pipeline
                        .enqueue_thumbnails(self.thumb_epoch, &[(vis_idx, res.out_path.clone(), fp)]);
                }
                // Force an immediate background refresh so exported files appear right away.
                self.last_folder_watch = Instant::now() - Duration::from_secs(10);
                if self.export_total <= 1 {
                    self.set_toast(
                        format!(
                            "Exported {} ({}×{}) in {:.0} ms",
                            res.out_path.display(),
                            res.width,
                            res.height,
                            res.elapsed_ms
                        ),
                        false,
                    );
                }
            }
            if self.export_remaining == 0 {
                self.is_exporting = false;
                if self.export_total > 1 {
                    let elapsed = self
                        .export_started_at
                        .map(|t| t.elapsed().as_secs_f32())
                        .unwrap_or(0.0);
                    if self.export_errors > 0 {
                        self.set_toast(
                            format!(
                                "Exported {} of {} image(s) ({} failed) in {:.1}s",
                                self.export_done, self.export_total, self.export_errors, elapsed
                            ),
                            true,
                        );
                    } else {
                        self.set_toast(
                            format!(
                                "Exported {} image(s) in {:.1}s",
                                self.export_done, elapsed
                            ),
                            false,
                        );
                    }
                }
                self.export_started_at = None;
            } else if self.export_total > 1 {
                let completed = self.export_done + self.export_errors;
                self.set_toast(
                    format!("Exporting {completed}/{} image(s)...", self.export_total),
                    false,
                );
            }
        }
    }

    fn flush_tab_session(&mut self, tab_idx: usize) {
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        if tab.is_scanning {
            return;
        }
        if let Some(folder) = &tab.folder {
            let last_name = tab.selected_entry().map(|e| e.file_name.clone());
            let _ = save_folder_session_with_mode(
                &self.app_paths,
                folder,
                &tab.all_entries,
                &tab.trash_history,
                self.auto_advance,
                last_name,
                self.store_culling_data_in_working_folder,
            );
            tab.session_dirty = false;
            tab.last_session_save = Instant::now();
        }
    }

    fn flush_all_sessions(&mut self) {
        for i in 0..self.tabs.len() {
            self.flush_tab_session(i);
        }
    }

    fn launch_rawsuite_develop(&mut self, image_path: &Path) {
        if !is_supported_by_develop(image_path) {
            self.set_toast(
                "This file format is not supported by RawSuite: Develop.",
                true,
            );
            return;
        }
        let candidate = self
            .profile
            .rawsuite_develop_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_rawsuite_develop_path);

        let Some(exe) = candidate else {
            self.show_preferences_modal = true;
            self.set_toast(
                "RawSuite: Develop not found — select or Auto-Detect rawsuite-develop in Settings.",
                true,
            );
            return;
        };

        self.profile.rawsuite_develop_path = Some(exe.clone());
        self.rawsuite_develop_path_buf = exe.to_string_lossy().to_string();
        self.profile_dirty = true;

        match std::process::Command::new(&exe).arg(image_path).spawn() {
            Ok(child) => {
                let name = image_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "image".to_string());
                self.external_app_launch = Some(EditorLaunchState {
                    editor_name: "RawSuite: Develop".to_string(),
                    target_name: name.clone(),
                    started_at: Instant::now(),
                    child: Some(child),
                });
                self.set_toast(format!("Opening {name} in RawSuite: Develop..."), false);
            }
            Err(e) => {
                self.set_toast(format!("Failed to launch RawSuite: Develop: {e}"), true);
            }
        }
    }

    fn launch_rawsuite_starstacker(&mut self, folder_path: &Path) {
        if !folder_path.is_dir() {
            self.set_toast(
                format!(
                    "Cannot open folder in RawSuite - StarStacker: {} is unavailable.",
                    folder_path.display()
                ),
                true,
            );
            return;
        }

        let candidate = self
            .profile
            .rawsuite_starstacker_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_rawsuite_starstacker_path);

        let Some(exe) = candidate else {
            self.show_preferences_modal = true;
            self.prefs_tab = PrefsTab::ExternalEditors;
            self.set_toast(
                "RawSuite - StarStacker not found — select or Auto-Detect rawsuite-starstacker in Settings.",
                true,
            );
            return;
        };

        self.profile.rawsuite_starstacker_path = Some(exe.clone());
        self.rawsuite_starstacker_path_buf = exe.to_string_lossy().to_string();
        self.profile_dirty = true;

        match std::process::Command::new(&exe).arg(folder_path).spawn() {
            Ok(child) => {
                let name = folder_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| folder_path.display().to_string());
                self.external_app_launch = Some(EditorLaunchState {
                    editor_name: "RawSuite - StarStacker".to_string(),
                    target_name: name.clone(),
                    started_at: Instant::now(),
                    child: Some(child),
                });
                self.set_toast(
                    format!("Opening folder {name} in RawSuite - StarStacker..."),
                    false,
                );
            }
            Err(e) => {
                self.set_toast(
                    format!("Failed to launch RawSuite - StarStacker: {e}"),
                    true,
                );
            }
        }
    }

    fn launch_lightroom(&mut self, image_path: &Path) {
        let candidate = self
            .profile
            .lightroom_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_lightroom_path);

        let Some(exe) = candidate else {
            self.show_preferences_modal = true;
            self.set_toast(
                "Lightroom not found — select or Auto-Detect Lightroom executable in Preferences.",
                true,
            );
            return;
        };

        self.profile.lightroom_path = Some(exe.clone());
        self.lightroom_path_buf = exe.to_string_lossy().to_string();
        self.profile_dirty = true;

        match std::process::Command::new(&exe).arg(image_path).spawn() {
            Ok(child) => {
                let name = image_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "image".to_string());
                self.external_app_launch = Some(EditorLaunchState {
                    editor_name: "Lightroom".to_string(),
                    target_name: name.clone(),
                    started_at: Instant::now(),
                    child: Some(child),
                });
                self.set_toast(format!("Opening {name} in Lightroom..."), false);
            }
            Err(e) => {
                self.set_toast(format!("Failed to launch Lightroom: {e}"), true);
            }
        }
    }

    fn launch_gimp(&mut self, image_path: &Path) {
        let candidate = self
            .profile
            .gimp_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(autodetect_gimp_path);

        let Some(exe) = candidate else {
            self.show_preferences_modal = true;
            self.set_toast(
                "GIMP not found — select or Auto-Detect GIMP executable in Preferences.",
                true,
            );
            return;
        };

        self.profile.gimp_path = Some(exe.clone());
        self.gimp_path_buf = exe.to_string_lossy().to_string();
        self.profile_dirty = true;

        match std::process::Command::new(&exe).arg(image_path).spawn() {
            Ok(child) => {
                let name = image_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "image".to_string());
                self.external_app_launch = Some(EditorLaunchState {
                    editor_name: "GIMP".to_string(),
                    target_name: name.clone(),
                    started_at: Instant::now(),
                    child: Some(child),
                });
                self.set_toast(format!("Opening {name} in GIMP..."), false);
            }
            Err(e) => {
                self.set_toast(format!("Failed to launch GIMP: {e}"), true);
            }
        }
    }

    fn open_in_configured_double_click_app(&mut self, image_path: &Path) {
        match self.thumb_double_click_app {
            ThumbDoubleClickTarget::RawSuiteDevelop => self.launch_rawsuite_develop(image_path),
            ThumbDoubleClickTarget::Lightroom => self.launch_lightroom(image_path),
            ThumbDoubleClickTarget::Gimp => self.launch_gimp(image_path),
            ThumbDoubleClickTarget::LoupeView => self.view_mode = ViewMode::Loupe,
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, fullscreen: bool) {
        self.pending_startup_fullscreen = false;
        if self.is_fullscreen == fullscreen {
            return;
        }
        self.is_fullscreen = fullscreen;
        self.profile_dirty = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
    }

    fn sync_user_profile(&mut self, ctx: &egui::Context, force_save: bool) {
        let mut next = self.profile.clone();
        if !self.is_fullscreen {
            ctx.input(|i| {
                let vp = i.viewport();
                if let Some(maximized) = vp.maximized {
                    next.maximized = maximized;
                }
                if !next.maximized {
                    if let Some(inner) = vp.inner_rect
                        && inner.width() >= 300.0 && inner.height() >= 200.0 {
                            next.window_size = [inner.width(), inner.height()];
                        }
                    if let Some(outer) = vp.outer_rect {
                        next.window_pos = Some([outer.min.x, outer.min.y]);
                    }
                }
            });
        }
        next.fullscreen = self.is_fullscreen;
        next.show_tab_bar = self.show_tab_bar;
        next.show_top_toolbar = self.show_top_toolbar;
        next.show_filmstrip = self.show_filmstrip;
        next.show_action_dock = self.show_action_dock;
        next.show_inspector = self.show_inspector;
        next.show_folder_tree = self.show_folder_tree;
        next.show_focus_point = self.show_focus_point;
        next.subject_tracking_zoom = self.subject_tracking_zoom;
        next.thumb_double_click_app = self.thumb_double_click_app;
        next.load_full_res_on_zoom = self.load_full_res_on_zoom;
        next.swipe_navigation_enabled = self.swipe_navigation_enabled;
        next.section_open_states = self.section_open_states.clone();
        next.fullscreen_panels = self.fullscreen_panels.clone();
        next.fullscreen_panels_by_screen = self.fullscreen_panels_by_screen.clone();
        next.store_culling_data_in_working_folder = self.store_culling_data_in_working_folder;
        next.auto_check_updates = self.auto_check_updates;
        next.last_update_check_unix = self.last_update_check_unix;
        next.associated_extensions = self.associated_extensions.clone();
        next.sort_mode = self.sort_mode;
        next.grouping_mode = self.grouping_mode;
        next.grouping_burst_gap_ms = self.grouping_burst_gap_ms;
        next.grouping_pick_sharpest = self.grouping_pick_sharpest;
        next.grouping_pick_count = self.grouping_pick_count;
        next.grouping_sensitivity = self.similarity_sensitivity;
        next.grouping_custom_thresh = self.similarity_custom_thresh;
        next.grouping_include_ungrouped = self.include_ungrouped_in_picks;
        next.export_settings = self.export_settings.clone();
        next.inspector_width = self.inspector_width;
        next.folder_tree_width = self.folder_tree_width;
        next.filmstrip_height = self.filmstrip_height;
        next.auto_advance = self.auto_advance;
        next.view_mode = self.view_mode;
        next.last_opened_folders = self.tabs.iter().filter_map(|t| t.folder.clone()).collect();
        next.last_opened_files = self
            .tabs
            .iter()
            .filter(|t| t.folder.is_some())
            .map(|t| {
                t.selected_entry()
                    .map(|e| e.file_name.clone())
                    .or_else(|| t.pending_select_file.clone())
            })
            .collect();
        next.active_folder_index = self.active_tab_idx;

        if next != self.profile {
            self.profile = next;
            self.profile_dirty = true;
        }
        if force_save
            || (self.profile_dirty && self.last_profile_save.elapsed() > Duration::from_secs(2))
        {
            let _ = save_user_profile(&self.profile);
            self.profile_dirty = false;
            self.last_profile_save = Instant::now();
        }
    }

    fn effective_associated_exts(&self) -> Vec<String> {
        match &self.associated_extensions {
            Some(list) => win_shell::all_supported_exts()
                .into_iter()
                .filter(|ext| list.iter().any(|selected| selected == ext))
                .map(|ext| ext.to_string())
                .collect(),
            None => win_shell::all_supported_exts()
                .into_iter()
                .map(|ext| ext.to_string())
                .collect(),
        }
    }

    fn apply_associated_exts(&mut self, selected: Vec<String>) {
        match win_shell::apply_file_type_selection(&selected) {
            Ok(()) => {
                self.associated_extensions = Some(selected);
                self.set_toast("Updated file type associations.", false);
            }
            Err(err) => self.set_toast(err, true),
        }
    }

    fn start_update_check(&mut self, repaint: Option<egui::Context>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        self.update_rx = Some(rx);
        self.update_busy = true;
        self.update_available = None;
        self.update_status = "Checking for updates...".to_string();
        self.last_update_check_unix = updater::now_unix();
        updater::spawn_check(tx, repaint);
    }

    fn start_update_download(&mut self, repaint: Option<egui::Context>) {
        let Some(release) = self.update_available.clone() else {
            return;
        };
        let url = release.msi_url.clone().or_else(|| release.zip_url.clone());
        let Some(url) = url else {
            let _ = open::that(&release.page_url);
            return;
        };
        let file_name = url
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("rawsuite-pick-update.msi")
            .to_string();
        let (tx, rx) = crossbeam_channel::unbounded();
        self.update_rx = Some(rx);
        self.update_busy = true;
        self.update_status = format!("Downloading {file_name}...");
        updater::spawn_download_with_progress(tx, url, file_name, repaint);
    }

    fn poll_update_events(&mut self, ctx: &egui::Context) {
        if !self.update_check_started {
            self.update_check_started = true;
            let now = updater::now_unix();
            if self.auto_check_updates
                && now.saturating_sub(self.last_update_check_unix) >= 86_400
            {
                self.start_update_check(Some(ctx.clone()));
            }
        }
        let events: Vec<updater::UpdateEvent> = match &self.update_rx {
            Some(rx) => {
                let mut drained = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    drained.push(event);
                }
                drained
            }
            None => Vec::new(),
        };
        let received = !events.is_empty();
        for event in events {
            match event {
                updater::UpdateEvent::Checking => {
                    self.update_status = "Checking for updates...".to_string();
                }
                updater::UpdateEvent::Available(release) => {
                    self.update_busy = false;
                    self.update_status = format!(
                        "Update available: {} ({})",
                        release.name, release.version
                    );
                    let message = self.update_status.clone();
                    self.update_available = Some(release);
                    self.set_toast(message, false);
                }
                updater::UpdateEvent::UpToDate => {
                    self.update_busy = false;
                    self.update_status = format!(
                        "You're up to date (version {}).",
                        updater::current_version()
                    );
                }
                updater::UpdateEvent::DownloadProgress(downloaded, total) => {
                    self.update_status = if total > 0 {
                        format!(
                            "Downloading update... {:.1} / {:.1} MB",
                            downloaded as f64 / 1_000_000.0,
                            total as f64 / 1_000_000.0
                        )
                    } else {
                        format!(
                            "Downloading update... {:.1} MB",
                            downloaded as f64 / 1_000_000.0
                        )
                    };
                }
                updater::UpdateEvent::Downloaded(path) => {
                    self.update_busy = false;
                    let is_installer = path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("msi")
                                || ext.eq_ignore_ascii_case("dmg")
                                || ext.eq_ignore_ascii_case("appimage")
                        });
                    if is_installer {
                        match updater::launch_msi(&path) {
                            Ok(()) => {
                                self.update_status =
                                    "Installer launched. Close RawSuite: Pick to complete the update."
                                        .to_string();
                                self.set_toast(self.update_status.clone(), false);
                            }
                            Err(error) => {
                                self.update_status = error.clone();
                                self.set_toast(error, true);
                            }
                        }
                    } else {
                        self.update_status =
                            "Downloaded the portable zip; opening the release page...".to_string();
                        if let Some(release) = &self.update_available {
                            let _ = open::that(&release.page_url);
                        }
                    }
                }
                updater::UpdateEvent::Failed(error) => {
                    self.update_busy = false;
                    self.update_status = error.clone();
                    self.set_toast(error, true);
                }
            }
        }
        if received {
            ctx.request_repaint();
        }
    }

    fn pin_compare_image(&mut self, path: PathBuf, focus: Option<FocusPoint>) {
        self.pinned_compare_path = Some(path.clone());
        self.pinned_compare_focus = focus;
        let tier = self.desired_main_tier();
        self.compare_frame = self
            .pipeline
            .get_cached_main(&path, tier)
            .or_else(|| self.pipeline.get_cached_main(&path, DecodeTier::Preview))
            .or_else(|| self.pipeline.get_cached_thumbnail(&path));
        if self.compare_frame.as_ref().is_none_or(|f| f.tier < tier) {
            self.trigger_current_decode();
        }
    }

    pub(super) fn add_multi_compare_pin(&mut self, path: PathBuf, focus: Option<FocusPoint>) -> bool {
        if self.multi_compare_pins.iter().any(|(p, _)| p == &path) {
            return false;
        }
        if self.multi_compare_pins.len() >= MAX_MULTI_COMPARE {
            return false;
        }
        let tier = self.desired_main_tier();
        let cached = self
            .pipeline
            .get_cached_main(&path, tier)
            .or_else(|| self.pipeline.get_cached_main(&path, DecodeTier::Preview))
            .or_else(|| self.pipeline.get_cached_thumbnail(&path));
        if let Some(frame) = cached {
            self.multi_compare_frames.insert(path.clone(), frame);
        }
        self.multi_compare_pins.push((path.clone(), focus));
        if self
            .multi_compare_frames
            .get(&path)
            .is_none_or(|f| f.tier < tier)
        {
            self.trigger_current_decode();
        }
        true
    }

    pub(super) fn remove_multi_compare_pin(&mut self, path: &Path) {
        self.multi_compare_pins.retain(|(p, _)| p != path);
        self.multi_compare_frames.remove(path);
    }

    pub(super) fn open_multi_compare_from_selection(&mut self) -> bool {
        let selected: Vec<(PathBuf, Option<FocusPoint>)> = {
            let tab = self.tab();
            tab.visible_indices
                .iter()
                .filter_map(|&idx| tab.all_entries.get(idx))
                .filter(|e| tab.selected_paths.contains(&e.path))
                .take(MAX_MULTI_COMPARE)
                .map(|e| (e.path.clone(), e.exif.focus_point))
                .collect()
        };
        if selected.len() < 2 {
            return false;
        }
        let total_selected = self.tab().selected_paths.len();
        self.clear_multi_compare_pins();
        for (path, fp) in selected {
            self.add_multi_compare_pin(path, fp);
        }
        self.view_mode = ViewMode::MultiCompare;
        if total_selected > MAX_MULTI_COMPARE {
            self.set_toast(
                format!(
                    "Multi-Compare opened first {MAX_MULTI_COMPARE} of {total_selected} selected photos."
                ),
                false,
            );
        } else {
            self.set_toast(
                format!(
                    "Multi-Compare opened with {} selected photos.",
                    self.multi_compare_pins.len()
                ),
                false,
            );
        }
        true
    }

    pub(super) fn clear_multi_compare_pins(&mut self) {
        self.multi_compare_pins.clear();
        self.multi_compare_frames.clear();
    }

    fn trigger_current_decode(&mut self) {
        let Some(entry) = self.tab().selected_entry().cloned() else {
            if let Some(video) = &self.video_playback {
                video.stop();
                self.video_generation = video.generation();
            }
            self.active_video_path = None;
            self.video_playing = false;
            self.current_frame = None;
            self.main_is_loading = false;
            return;
        };

        if entry.is_video {
            self.pipeline.cancel_active_main();
            if self.active_video_path.as_ref() == Some(&entry.path) {
                return;
            }
            self.active_video_path = Some(entry.path.clone());
            self.current_frame = None;
            self.video_texture = None;
            self.video_duration = None;
            self.active_decode_error = None;
            self.main_is_loading = true;
            self.video_playing = true;
            if let Some(video) = &self.video_playback {
                self.video_generation = video.play(entry.path, 1600);
            } else {
                self.video_playing = false;
                self.main_is_loading = false;
                self.active_decode_error = Some((
                    entry.path,
                    "Video playback worker could not be started.".to_string(),
                ));
            }
            return;
        }

        if self.active_video_path.take().is_some() {
            if let Some(video) = &self.video_playback {
                video.stop();
                self.video_generation = video.generation();
            }
            self.video_texture = None;
            self.video_duration = None;
            self.video_playing = false;
        }

        let tier = self.desired_main_tier();
        self.pipeline.set_raw_scale_pct(self.desired_raw_scale_pct());
        self.active_decode_error = None;
        if tier != DecodeTier::FullRaw
            && self
                .current_frame
                .as_ref()
                .is_some_and(|frame| frame.path == entry.path && frame.tier >= tier)
        {
            self.main_is_loading = false;
            return;
        }
        self.main_load_started_at = Instant::now();

        if let Some(cached) = self.pipeline.get_cached_main(&entry.path, tier) {
            self.last_main_load_ms = cached.decode_ms;
            self.main_is_loading = false;
            self.current_frame = Some(cached);
        } else if let Some(preview) = self
            .pipeline
            .get_cached_main(&entry.path, DecodeTier::Preview)
        {
            self.last_main_load_ms = preview.decode_ms;
            self.main_is_loading = true;
            self.current_frame = Some(preview);
        } else if let Some(thumb) = self.pipeline.get_cached_thumbnail(&entry.path) {
            self.main_is_loading = true;
            self.current_frame = Some(thumb);
        } else {
            self.main_is_loading = true;
            self.current_frame = None;
        }

        let mut lookahead = Vec::new();
        if let Some(pin) = &self.pinned_compare_path
            && self
                .compare_frame
                .as_ref()
                .is_none_or(|f| &f.path != pin || f.tier < tier)
            {
                lookahead.push(pin.clone());
            }
        for (pin, _) in &self.multi_compare_pins {
            if self
                .multi_compare_frames
                .get(pin)
                .is_none_or(|f| f.tier < tier)
                && !lookahead.contains(pin)
            {
                lookahead.push(pin.clone());
            }
        }
        let tab = self.tab();
        let len = tab.visible_indices.len();
        if len > 1 {
            let offsets: [isize; 7] = if tab.nav_direction >= 0 {
                [1, 2, 3, -1, 4, 5, -2]
            } else {
                [-1, -2, -3, 1, -4, -5, 2]
            };
            for off in offsets {
                let target = tab.selected_visible_pos as isize + off;
                if target >= 0 && (target as usize) < len {
                    let idx = tab.visible_indices[target as usize];
                    let candidate = &tab.all_entries[idx];
                    if !candidate.is_video {
                        lookahead.push(candidate.path.clone());
                    }
                }
            }
        }

        self.pipeline.request_selection(
            entry.path,
            lookahead,
            tier,
            self.max_gpu_dim,
            PREVIEW_MAX_EDGE,
        );
    }

    fn set_raw_view_mode(&mut self, mode: rawsuite_pick_io::persistence::RawViewMode) {
        if self.profile.raw_view_mode == mode && self.full_raw_demosaic == mode.is_raw() {
            return;
        }
        self.profile.raw_view_mode = mode;
        self.full_raw_demosaic = mode.is_raw();
        self.profile_dirty = true;
        self.pipeline.set_raw_scale_pct(self.desired_raw_scale_pct());
        self.trigger_current_decode();
    }

    fn set_raw_zoom_mode(&mut self, mode: rawsuite_pick_io::persistence::RawZoomMode) {
        if self.profile.raw_zoom_mode == mode {
            return;
        }
        self.profile.raw_zoom_mode = mode;
        self.profile_dirty = true;
        self.pipeline.set_raw_scale_pct(self.desired_raw_scale_pct());
        self.trigger_current_decode();
    }

    fn toggle_raw_view_mode(&mut self) {
        use rawsuite_pick_io::persistence::RawViewMode;
        let all = RawViewMode::ALL;
        let cur_idx = all
            .iter()
            .position(|&m| m == self.profile.raw_view_mode)
            .unwrap_or(0);
        let next = all[(cur_idx + 1) % all.len()];
        self.set_raw_view_mode(next);
    }

    fn restart_video(&mut self) {
        let Some(path) = self.active_video_path.clone() else {
            return;
        };
        let Some(video) = &self.video_playback else {
            return;
        };
        self.video_generation = video.play(path, 1600);
        self.video_playing = true;
        self.main_is_loading = true;
        self.active_decode_error = None;
    }

    fn stop_video(&mut self) {
        if let Some(video) = &self.video_playback {
            video.stop();
            self.video_generation = video.generation();
        }
        self.video_playing = false;
        self.main_is_loading = false;
    }

    fn select_pos(&mut self, new_pos: usize, reset_zoom: bool) {
        if self.tab().visible_indices.is_empty() {
            return;
        }
        let clamped = new_pos.min(self.tab().visible_indices.len() - 1);
        let changed = clamped != self.tab().selected_visible_pos;
        {
            let tab = self.tab_mut();
            if changed {
                tab.nav_direction = if clamped > tab.selected_visible_pos {
                    1
                } else {
                    -1
                };
                tab.selected_visible_pos = clamped;
                tab.session_dirty = true;
            }
            tab.clear_multi_selection_to_current();
        }
        if changed {
            self.scroll_filmstrip_to_selected = true;
            if reset_zoom {
                self.reset_viewport_zoom();
            } else if !self.fit_mode && self.subject_tracking_zoom {
                self.center_pan_on_focus_point(self.last_viewport_size);
            }
            self.trigger_current_decode();
        }
    }

    fn select_pos_with_modifiers(
        &mut self,
        new_pos: usize,
        modifiers: egui::Modifiers,
        reset_zoom: bool,
    ) {
        if self.tab().visible_indices.is_empty() {
            return;
        }
        let clamped = new_pos.min(self.tab().visible_indices.len() - 1);
        let prev_pos = self.tab().selected_visible_pos;
        {
            let tab = self.tab_mut();
            if clamped != prev_pos {
                tab.nav_direction = if clamped > prev_pos { 1 } else { -1 };
            }
            tab.select_with_modifiers(clamped, modifiers);
            tab.session_dirty = true;
        }
        if clamped != prev_pos {
            self.scroll_filmstrip_to_selected = true;
            if reset_zoom {
                self.reset_viewport_zoom();
            } else if !self.fit_mode && self.subject_tracking_zoom {
                self.center_pan_on_focus_point(self.last_viewport_size);
            }
            self.trigger_current_decode();
        }
    }

    fn step_selection(&mut self, delta: isize) {
        let len = self.tab().visible_indices.len();
        if len == 0 {
            return;
        }
        let next =
            (self.tab().selected_visible_pos as isize + delta).clamp(0, len as isize - 1) as usize;
        self.select_pos(next, false);
    }

    /// `Shift+←/→`: step the active thumbnail while extending the multi-selection
    /// from the anchor (same range semantics as `Shift+Click`).
    fn step_selection_extending(&mut self, delta: isize) {
        if self.tab().visible_indices.is_empty() {
            return;
        }
        let changed = {
            let tab = self.tab_mut();
            let changed = tab.extend_selection_by(delta);
            tab.session_dirty = true;
            changed
        };
        if changed {
            self.scroll_filmstrip_to_selected = true;
            if !self.fit_mode && self.subject_tracking_zoom {
                self.center_pan_on_focus_point(self.last_viewport_size);
            }
            self.trigger_current_decode();
        }
    }

    fn reset_viewport_zoom(&mut self) {
        self.zoom = 1.0;
        self.pan_norm = Vec2::ZERO;
        self.fit_mode = true;
        self.pending_zoom_100 = None;
    }

    fn center_pan_on_focus_point(&mut self, viewport_size: Vec2) {
        let fp = self.tab().selected_entry().and_then(|e| e.exif.focus_point);
        if let (Some(fp), Some(frame)) = (fp, &self.current_frame) {
            let vp_w = viewport_size.x.max(1.0);
            let vp_h = viewport_size.y.max(1.0);
            let iw = frame.source_width.max(frame.width).max(1) as f32;
            let ih = frame.source_height.max(frame.height).max(1) as f32;
            let fit_scale = (vp_w / iw).min(vp_h / ih);
            let uv_scale_x = (iw * fit_scale * self.zoom) / vp_w;
            let uv_scale_y = (ih * fit_scale * self.zoom) / vp_h;
            self.pan_norm = Vec2::new(
                (0.5 - fp.norm_x) * uv_scale_x,
                (0.5 - fp.norm_y) * uv_scale_y,
            );
        } else {
            self.pan_norm = Vec2::ZERO;
        }
    }

    fn zoom_target_tier(&self) -> DecodeTier {
        use rawsuite_pick_io::persistence::{RawViewMode, RawZoomMode};
        match self.profile.raw_zoom_mode {
            RawZoomMode::EmbeddedFullRes => DecodeTier::FullRes,
            RawZoomMode::Raw100Gpu => DecodeTier::FullRaw,
            RawZoomMode::Disabled => match self.profile.raw_view_mode {
                RawViewMode::QuickLook => DecodeTier::Preview,
                RawViewMode::Raw25 | RawViewMode::Raw50 => DecodeTier::FullRaw,
            },
        }
    }

    fn apply_100_percent_zoom(&mut self, viewport_size: Vec2) {
        if let Some(frame) = &self.current_frame {
            let img_w = frame.source_width.max(frame.width).max(1) as f32;
            let img_h = frame.source_height.max(frame.height).max(1) as f32;
            let fit_scale = (viewport_size.x / img_w)
                .min(viewport_size.y / img_h)
                .max(0.01);
            let target_zoom = (1.0 / fit_scale).clamp(1.0, 12.0);
            self.zoom = target_zoom;
            self.fit_mode = false;
            if self.subject_tracking_zoom {
                self.center_pan_on_focus_point(viewport_size);
            } else {
                self.pan_norm = Vec2::ZERO;
            }
        }
    }

    fn toggle_100_percent_zoom(&mut self, viewport_size: Vec2) {
        if !self.fit_mode && self.zoom > 1.05 {
            self.reset_viewport_zoom();
            return;
        }
        let Some(entry) = self.tab().selected_entry().cloned() else {
            return;
        };
        let target_tier = self.zoom_target_tier();
        let target_scale = if self.profile.raw_zoom_mode
            == rawsuite_pick_io::persistence::RawZoomMode::Raw100Gpu
        {
            100
        } else {
            self.profile.raw_view_mode.scale_pct()
        };
        self.pipeline.set_raw_scale_pct(target_scale);

        // Apply the full-res frame FIRST so the 1:1 zoom factor is computed from its real dimensions.
        let already_loaded = self
            .current_frame
            .as_ref()
            .is_some_and(|f| f.path == entry.path && f.tier >= target_tier);
        if already_loaded {
            self.pending_zoom_100 = None;
            self.apply_100_percent_zoom(viewport_size);
        } else if let Some(cached) = self.pipeline.get_cached_main(&entry.path, target_tier) {
            self.last_main_load_ms = cached.decode_ms;
            self.main_is_loading = false;
            self.current_frame = Some(cached);
            self.pending_zoom_100 = None;
            self.apply_100_percent_zoom(viewport_size);
        } else {
            self.pending_zoom_100 = Some((entry.path.clone(), viewport_size));
            self.main_is_loading = true;
            self.main_load_started_at = Instant::now();
            self.pipeline.request_selection(
                entry.path,
                Vec::new(),
                target_tier,
                self.max_gpu_dim,
                PREVIEW_MAX_EDGE,
            );
        }
    }

    fn set_current_flag(&mut self, flag: CullFlag) {
        let multi_cnt = self.tab().selected_paths.len();
        let auto = self.auto_advance;
        let (rebuilt, step_next) = self.tab_mut().apply_flag(flag, auto);
        if multi_cnt > 1 {
            self.set_toast(
                format!("Marked {multi_cnt} selected images as {}.", flag.label()),
                false,
            );
        }
        if rebuilt {
            self.trigger_current_decode();
        } else if step_next {
            self.step_selection(1);
        }
    }

    fn set_current_rating(&mut self, rating: u8) {
        let multi_cnt = self.tab().selected_paths.len();
        let auto = self.auto_advance;
        let (rebuilt, step_next) = self.tab_mut().apply_rating(rating, auto);
        if multi_cnt > 1 {
            let msg = if rating == 0 {
                format!("Cleared rating on {multi_cnt} selected images.")
            } else {
                format!("Rated {multi_cnt} selected images with {rating} star(s).")
            };
            self.set_toast(msg, false);
        }
        if rebuilt {
            self.trigger_current_decode();
        } else if step_next {
            self.step_selection(1);
        }
    }

    fn unmark_all_entries(&mut self) {
        let mut count = 0usize;
        {
            let tab = self.tab_mut();
            for entry in &mut tab.all_entries {
                if entry.flag != CullFlag::Unmarked {
                    entry.flag = CullFlag::Unmarked;
                    count += 1;
                }
            }
            if count > 0 {
                tab.session_dirty = true;
                tab.rebuild_visible_list(None);
            }
        }
        if count == 0 {
            self.set_toast("All images are already unmarked.", false);
        } else {
            self.flush_tab_session(self.active_tab_idx);
            self.trigger_current_decode();
            self.set_toast(format!("Unmarked {count} image(s)."), false);
        }
    }

    fn request_trash_modal(&mut self, kind: TrashBatchKind) {
        let current_idx = self.tab().selected_all_index();
        let targets = if kind == TrashBatchKind::Duplicates {
            self.tab()
                .all_entries
                .iter()
                .filter(|e| self.tab().duplicate_paths.contains(&e.path))
                .map(|e| e.path.clone())
                .collect()
        } else if kind == TrashBatchKind::CurrentOnly {
            self.tab()
                .selected_entries_in_order()
                .into_iter()
                .map(|e| e.path.clone())
                .collect()
        } else {
            collect_trash_targets(&self.tab().all_entries, current_idx, kind)
        };
        if targets.is_empty() {
            self.set_toast("No matching files to move to Recycle Bin.", false);
            return;
        }
        self.pending_trash_modal = Some(PendingTrashModal { kind, targets });
    }

    fn start_rename_by_date_job(&mut self, ctx: &egui::Context) {
        if self.active_tool_job.is_some() || self.tab().all_entries.is_empty() {
            return;
        }
        let tab_id = self.tab().id;
        let entries = self.tab().all_entries.clone();
        let (tx, rx) = unbounded();
        let ctx_w = ctx.clone();

        std::thread::Builder::new()
            .name("sc-tools-rename".to_string())
            .spawn(move || {
                let plan = plan_date_taken_renames(&entries);
                let result = execute_rename_plan(&plan);
                let _ = tx.send(ToolJobResult::Renamed { tab_id, result });
                ctx_w.request_repaint();
            })
            .ok();

        self.active_tool_job = Some(ActiveToolJob {
            label: "Renaming files by Date Taken...",
            done: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            total: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx,
        });
    }

    fn start_find_duplicates_job(&mut self, ctx: &egui::Context) {
        if self.active_tool_job.is_some() || self.tab().all_entries.is_empty() {
            return;
        }
        let tab_id = self.tab().id;
        let entries = self.tab().all_entries.clone();
        let (tx, rx) = unbounded();
        let ctx_w = ctx.clone();

        std::thread::Builder::new()
            .name("sc-tools-dups".to_string())
            .spawn(move || {
                let result = find_exact_duplicates(&entries);
                let _ = tx.send(ToolJobResult::DuplicatesFound { tab_id, result });
                ctx_w.request_repaint();
            })
            .ok();

        self.active_tool_job = Some(ActiveToolJob {
            label: "Scanning for exact duplicates...",
            done: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            total: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx,
        });
    }

    fn start_group_similar_job(&mut self, ctx: &egui::Context) {
        if self.active_tool_job.is_some() || self.tab().all_entries.is_empty() {
            return;
        }
        let tab_id = self.tab().id;
        let entries = self.tab().all_entries.clone();
        let folder = self.tab().folder.clone();
        let sensitivity = match self.similarity_sensitivity {
            SimilaritySensitivity::Custom(_) => {
                SimilaritySensitivity::Custom(self.similarity_custom_thresh)
            }
            other => other,
        };
        let options = GroupingOptions {
            mode: self.grouping_mode,
            burst_gap_ms: self.grouping_burst_gap_ms,
            sensitivity,
        };
        let store_in_working_folder = self.store_culling_data_in_working_folder;
        let app_paths = AppPaths::resolve();
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let total = Arc::new(std::sync::atomic::AtomicUsize::new(entries.len()));
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_w = Arc::clone(&done);
        let total_w = Arc::clone(&total);
        let cancel_w = Arc::clone(&cancel);
        let (tx, rx) = unbounded();
        let ctx_w = ctx.clone();

        std::thread::Builder::new()
            .name("sc-tools-group".to_string())
            .spawn(move || {
                let result = group_similar_and_pick_sharpest_with_options(
                    &entries,
                    options,
                    Some(&app_paths),
                    folder.as_deref(),
                    store_in_working_folder,
                    &cancel_w,
                    |d, t| {
                        done_w.store(d, std::sync::atomic::Ordering::Relaxed);
                        total_w.store(t, std::sync::atomic::Ordering::Relaxed);
                        ctx_w.request_repaint();
                    },
                );
                let _ = tx.send(ToolJobResult::SimilarGrouped { tab_id, result });
                ctx_w.request_repaint();
            })
            .ok();

        self.active_tool_job = Some(ActiveToolJob {
            label: "Grouping similar bursts & scoring sharpness...",
            done,
            total,
            cancel,
            rx,
        });
    }

    fn mark_all_group_picks(&mut self) {
        let include_ungrouped = self.include_ungrouped_in_picks;
        let pick_count = self.grouping_pick_count.max(1);
        let (group_picked, single_picked) = {
            let tab = self.tab_mut();
            let Some(grouping) = tab.grouping_result.clone() else {
                return;
            };
            let (g_cnt, s_cnt) = apply_group_top_n_and_single_picks(
                &mut tab.all_entries,
                &grouping,
                pick_count,
                include_ungrouped,
            );
            tab.session_dirty = true;
            tab.rebuild_visible_list(None);
            (g_cnt, s_cnt)
        };
        self.flush_tab_session(self.active_tab_idx);
        self.trigger_current_decode();
        if include_ungrouped && single_picked > 0 {
            self.set_toast(
                format!(
                    "Marked {group_picked} top-{pick_count} group pick(s) + {single_picked} ungrouped single(s) as Picked."
                ),
                false,
            );
        } else {
            self.set_toast(
                format!("Marked {group_picked} top-{pick_count} group pick(s) as Picked."),
                false,
            );
        }
    }

    pub(super) fn clear_tab_grouping(&mut self) {
        let folder = {
            let tab = self.tab_mut();
            tab.grouping_result = None;
            tab.stack_groups = false;
            tab.expanded_stacks.clear();
            if matches!(
                tab.filter_mode,
                FilterMode::Grouped | FilterMode::BestPerGroup
            ) {
                tab.filter_mode = FilterMode::All;
            }
            tab.rebuild_visible_list(None);
            tab.folder.clone()
        };
        if let Some(dir) = folder {
            let mut cache = load_folder_ai_cache_with_mode(
                &self.app_paths,
                &dir,
                self.store_culling_data_in_working_folder,
            );
            if cache.last_grouping.is_some() {
                cache.last_grouping = None;
                let _ = save_folder_ai_cache_with_mode(
                    &self.app_paths,
                    &dir,
                    &cache,
                    self.store_culling_data_in_working_folder,
                );
            }
        }
        self.trigger_current_decode();
    }

    fn handle_tool_result(&mut self, msg: ToolJobResult) {
        match msg {
            ToolJobResult::Renamed { tab_id, result } => match result {
                Ok(renamed) => {
                    let count = renamed.len();
                    if count == 0 {
                        self.set_toast("All files are already in Date Taken order.", false);
                        return;
                    }
                    let map: HashMap<PathBuf, PathBuf> = renamed.into_iter().collect();
                    for old_p in map.keys() {
                        self.pipeline.evict_path(old_p);
                        self.thumb_textures.pop(old_p);
                        self.pending_thumb_frames.remove(old_p);
                    }
                    if let Some(pin) = &self.pinned_compare_path
                        && let Some(new_pin) = map.get(pin) {
                            self.pinned_compare_path = Some(new_pin.clone());
                        }
                    for (pin, _) in &mut self.multi_compare_pins {
                        if let Some(new_pin) = map.get(pin) {
                            if let Some(frame) = self.multi_compare_frames.remove(pin) {
                                self.multi_compare_frames.insert(new_pin.clone(), frame);
                            }
                            *pin = new_pin.clone();
                        }
                    }
                    if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
                        {
                            let tab = &mut self.tabs[tab_pos];
                            let prev_sel = tab.selected_entry().map(|e| {
                                map.get(&e.path)
                                    .and_then(|np| {
                                        np.file_name().map(|n| n.to_string_lossy().to_string())
                                    })
                                    .unwrap_or_else(|| e.file_name.clone())
                            });
                            let mut updated_dups = HashSet::new();
                            for dup in &tab.duplicate_paths {
                                updated_dups
                                    .insert(map.get(dup).cloned().unwrap_or_else(|| dup.clone()));
                            }
                            tab.duplicate_paths = updated_dups;

                            for entry in &mut tab.all_entries {
                                if let Some(new_path) = map.get(&entry.path) {
                                    entry.path = new_path.clone();
                                    if let Some(name) = new_path.file_name() {
                                        entry.file_name = name.to_string_lossy().to_string();
                                    }
                                }
                            }
                            sort_entries(&mut tab.all_entries, tab.sort_mode);
                            tab.session_dirty = true;
                            tab.rebuild_visible_list(prev_sel.as_deref());
                        }
                        self.flush_tab_session(tab_pos);
                        if tab_pos == self.active_tab_idx {
                            self.thumbs_loaded_for_tab.clear();
                            self.thumb_epoch = self.pipeline.reset_active_queues();
                            let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[tab_pos]
                                .visible_indices
                                .iter()
                                .enumerate()
                                .filter_map(|(vis_idx, &entry_idx)| {
                                    let e = self.tabs[tab_pos].all_entries.get(entry_idx)?;
                                    (!e.is_video)
                                        .then(|| (vis_idx, e.path.clone(), e.fingerprint()))
                                })
                                .collect();
                            self.pipeline
                                .enqueue_thumbnails(self.thumb_epoch, &thumb_items);
                            self.scroll_filmstrip_to_selected = true;
                            self.trigger_current_decode();
                        }
                    }
                    self.set_toast(
                        format!("Renamed {count} file(s) in Date Taken order."),
                        false,
                    );
                }
                Err(e) => {
                    self.set_toast(format!("Rename failed: {e}"), true);
                }
            },
            ToolJobResult::DuplicatesFound { tab_id, result } => {
                let dup_set: HashSet<PathBuf> = result.duplicate_paths.into_iter().collect();
                let dup_count = dup_set.len();
                if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
                    {
                        let tab = &mut self.tabs[tab_pos];
                        tab.duplicate_paths = dup_set.clone();
                        for entry in &mut tab.all_entries {
                            if dup_set.contains(&entry.path) {
                                entry.flag = CullFlag::Rejected;
                            }
                        }
                        tab.session_dirty = true;
                        tab.rebuild_visible_list(None);
                    }
                    self.flush_tab_session(tab_pos);
                    if tab_pos == self.active_tab_idx {
                        self.trigger_current_decode();
                    }
                }
                if dup_count == 0 {
                    self.set_toast("No exact duplicate images found in this folder.", false);
                } else {
                    self.set_toast(
                        format!(
                            "Marked {dup_count} exact duplicate(s) across {} group(s) (kept {} original(s)).",
                            result.group_count, result.kept_originals
                        ),
                        false,
                    );
                }
            }
            ToolJobResult::SimilarGrouped { tab_id, result } => {
                if result.cancelled {
                    self.set_toast("Similarity grouping cancelled.", false);
                    return;
                }
                let group_count = result.groups.len();
                let grouped_images = result.grouped_images;
                let pick_sharpest = self.grouping_pick_sharpest;
                let pick_count = self.grouping_pick_count.max(1);
                let include_ungrouped = self.include_ungrouped_in_picks;
                let mut auto_picked = (0usize, 0usize);
                if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
                    {
                        let tab = &mut self.tabs[tab_pos];
                        tab.expanded_stacks.clear();
                        if group_count > 0 {
                            if pick_sharpest {
                                auto_picked = apply_group_top_n_and_single_picks(
                                    &mut tab.all_entries,
                                    &result,
                                    pick_count,
                                    include_ungrouped,
                                );
                                tab.session_dirty = true;
                            }
                            tab.grouping_result = Some(result);
                            tab.stack_groups = true;
                        } else {
                            tab.grouping_result = None;
                            tab.stack_groups = false;
                        }
                        tab.rebuild_visible_list(None);
                    }
                    if pick_sharpest && group_count > 0 {
                        self.flush_tab_session(tab_pos);
                    }
                    if tab_pos == self.active_tab_idx {
                        self.trigger_current_decode();
                    }
                }
                if group_count == 0 {
                    self.set_toast(
                        "No similar/burst groups found with current grouping settings.",
                        false,
                    );
                } else if pick_sharpest {
                    let (g_cnt, s_cnt) = auto_picked;
                    if include_ungrouped && s_cnt > 0 {
                        self.set_toast(
                            format!(
                                "Found {group_count} group(s) ({grouped_images} frames) — picked {g_cnt} top-{pick_count} + {s_cnt} single(s)."
                            ),
                            false,
                        );
                    } else {
                        self.set_toast(
                            format!(
                                "Found {group_count} group(s) ({grouped_images} frames) — picked {g_cnt} top-{pick_count} sharpest."
                            ),
                            false,
                        );
                    }
                } else {
                    self.set_toast(
                        format!(
                            "Found {group_count} similar group(s) ({grouped_images} frames) — stacked."
                        ),
                        false,
                    );
                }
            }
        }
    }

    fn start_pending_trash(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.pending_trash_modal.take() else {
            return;
        };
        let tab_id = self.tab().id;
        let total = modal.targets.len();
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let done_worker = Arc::clone(&done);
        let (tx, rx) = unbounded();
        let ctx_worker = ctx.clone();
        let reason = modal.kind.title().to_string();
        let targets = modal.targets;

        std::thread::Builder::new()
            .name("sc-trash-worker".to_string())
            .spawn(move || {
                let outcome = move_paths_to_trash_with_progress(&targets, &reason, |cur, _| {
                    done_worker.store(cur, std::sync::atomic::Ordering::Relaxed);
                    ctx_worker.request_repaint();
                });
                let _ = tx.send(outcome);
                ctx_worker.request_repaint();
            })
            .ok();

        self.active_trash_job = Some(ActiveTrashJob {
            tab_id,
            total,
            done,
            rx,
        });
    }

    fn finish_trash_job(
        &mut self,
        tab_id: u64,
        outcome: TrashOutcome,
        frame_render_state: Option<&eframe::egui_wgpu::RenderState>,
    ) {
        let moved_set: HashSet<PathBuf> = outcome.moved_paths.iter().cloned().collect();

        for p in &moved_set {
            self.pipeline.evict_path(p);
            self.thumb_textures.pop(p);
            self.pending_thumb_frames.remove(p);
            if self.pinned_compare_path.as_ref() == Some(p) {
                self.pinned_compare_path = None;
                self.pinned_compare_focus = None;
                self.compare_frame = None;
            }
            self.remove_multi_compare_pin(p);
            if let Some(rs) = frame_render_state
                && let Some(gpu_state) = rs
                    .renderer
                    .read()
                    .callback_resources
                    .get::<GpuViewportState>()
                {
                    gpu_state.evict_path(p);
                }
        }

        if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
            let folder_to_refresh = self.tabs[tab_pos].folder.clone();
            {
                let tab = &mut self.tabs[tab_pos];
                tab.retain_after_trash(&moved_set);
                tab.trash_history.insert(0, outcome.log_entry.clone());
                tab.trash_history.truncate(20);
            }
            if let Some(folder) = folder_to_refresh {
                self.dir_tree_cache.remove(&folder);
            }
            self.flush_tab_session(tab_pos);
            if tab_pos == self.active_tab_idx {
                self.scroll_filmstrip_to_selected = true;
                self.trigger_current_decode();
            }
        }

        if outcome.failed.is_empty() {
            self.set_toast(
                format!(
                    "Moved {} file(s) safely to Windows Recycle Bin.",
                    outcome.moved_paths.len()
                ),
                false,
            );
        } else {
            self.set_toast(
                format!(
                    "Moved {} to Recycle Bin; {} failed.",
                    outcome.moved_paths.len(),
                    outcome.failed.len()
                ),
                true,
            );
        }
    }

    pub(super) fn section_open(&self, key: &str, default_open: bool) -> bool {
        *self.section_open_states.get(key).unwrap_or(&default_open)
    }

    pub(super) fn sync_section_state(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        key: &str,
        fallback: bool,
    ) {
        sync_section_open_state(&mut self.section_open_states, ctx, id, key, fallback);
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastNotice {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(4),
        });
    }

    fn poll_cache_cleanup(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.cache_cleanup_rx.try_recv() {
            match event.result {
                Ok(report) if event.notify => {
                    self.set_toast(
                        format!(
                            "Cache cleanup removed {} files ({:.1} MiB); {:.1} MiB remain.",
                            report.removed_files,
                            report.removed_bytes as f64 / (1024.0 * 1024.0),
                            report.remaining_bytes as f64 / (1024.0 * 1024.0)
                        ),
                        false,
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    self.set_toast(format!("Cache cleanup failed: {error}"), true);
                }
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn export_entries_parallel(
        &mut self,
        ctx: &egui::Context,
        format: ExportFormat,
        jobs: Vec<(PathBuf, PathBuf)>,
    ) -> bool {
        if self.is_exporting {
            self.set_toast("An export is already in progress...", false);
            return false;
        }
        if jobs.is_empty() {
            self.set_toast("No image selected to export.", true);
            return false;
        }

        let deduped = dedupe_export_paths(jobs);
        let total = deduped.len();
        let workers = total.min(
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(2, 4),
        );

        self.is_exporting = true;
        self.export_total = total;
        self.export_done = 0;
        self.export_errors = 0;
        self.export_remaining = total;
        self.export_started_at = Some(Instant::now());

        if total == 1 {
            self.set_toast(
                format!(
                    "Exporting {} at full resolution...",
                    deduped[0]
                        .1
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image")
                ),
                false,
            );
        } else {
            self.set_toast(
                format!("Exporting 0/{total} image(s) ({workers} parallel workers)..."),
                false,
            );
        }

        let (job_tx, job_rx) = unbounded::<(PathBuf, PathBuf)>();
        for job in deduped {
            let _ = job_tx.send(job);
        }
        drop(job_tx);

        for worker_idx in 0..workers {
            let rx = job_rx.clone();
            let tx = self.export_tx.clone();
            let egui_ctx = ctx.clone();
            std::thread::Builder::new()
                .name(format!("rawsuite-pick-export-{worker_idx}"))
                .spawn(move || {
                    while let Ok((source_path, out_path_buf)) = rx.recv() {
                        let t0 = Instant::now();
                        let decode_result =
                            rawsuite_pick_io::decoder::decode_for_export(&source_path, None);

                        let (width, height, error) = match decode_result {
                            Ok(frame) => {
                                let w = frame.width;
                                let h = frame.height;
                                if let Some(parent) = out_path_buf.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                if out_path_buf.exists() {
                                    let _ = rawsuite_pick_io::trash_ops::move_paths_to_trash(
                                        std::slice::from_ref(&out_path_buf),
                                        "export_overwrite",
                                    );
                                }
                                let mut tmp_name = out_path_buf.as_os_str().to_os_string();
                                tmp_name.push(format!(
                                    ".rawsuite-export.part.{}",
                                    format.extension()
                                ));
                                let tmp_path = PathBuf::from(tmp_name);
                                match export_image_with_metadata(
                                    &frame.rgba,
                                    w,
                                    h,
                                    format,
                                    &tmp_path,
                                    &source_path,
                                ) {
                                    Ok(()) => {
                                        if let Err(e) = std::fs::rename(&tmp_path, &out_path_buf) {
                                            let _ = std::fs::remove_file(&tmp_path);
                                            (w, h, Some(format!("Failed to finalize export: {e}")))
                                        } else {
                                            (w, h, None)
                                        }
                                    }
                                    Err(e) => {
                                        let _ = std::fs::remove_file(&tmp_path);
                                        (w, h, Some(format!("Export encoding failed: {e}")))
                                    }
                                }
                            }
                            Err(e) => (0, 0, Some(format!("Full-res decode failed: {e}"))),
                        };

                        let _ = tx.send(ExportJobResult {
                            out_path: out_path_buf,
                            width,
                            height,
                            elapsed_ms: t0.elapsed().as_secs_f32() * 1000.0,
                            error,
                        });
                        egui_ctx.request_repaint();
                    }
                })
                .ok();
        }
        true
    }

    pub(super) fn export_current_quick(&mut self, ctx: &egui::Context, format: ExportFormat) {
        let entries: Vec<ImageEntry> = self
            .tab()
            .selected_entries_in_order()
            .into_iter()
            .cloned()
            .collect();
        if entries.is_empty() {
            self.set_toast("No image selected to export.", true);
            return;
        }
        let ext = format.extension();
        if entries.len() > 1 {
            let Some(out_dir) = rfd::FileDialog::new()
                .set_title(format!("Export {} images to folder", entries.len()))
                .pick_folder()
            else {
                return;
            };
            let jobs: Vec<(PathBuf, PathBuf)> = entries
                .into_iter()
                .map(|e| {
                    let stem = e
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("export");
                    let out_path = out_dir.join(format!("{stem}.{ext}"));
                    (e.path, out_path)
                })
                .collect();
            self.export_entries_parallel(ctx, format, jobs);
            return;
        }
        let entry = &entries[0];
        let default_name = entry
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("export");
        let Some(out_path) = rfd::FileDialog::new()
            .set_file_name(format!("{default_name}.{ext}"))
            .add_filter(ext.to_uppercase(), &[ext])
            .save_file()
        else {
            return;
        };
        self.export_entries_parallel(ctx, format, vec![(entry.path.clone(), out_path)]);
    }
}

impl eframe::App for RawSuitePickApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let _frame_guard = self.freeze_watchdog.begin_frame();
        win_shell::set_window_handle(frame);
        let ctx = ui.ctx().clone();
        if self.pending_startup_fullscreen {
            self.pending_startup_fullscreen = false;
            if self.is_fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
        }
        if let Some(tray) = &mut self.system_tray {
            tray.update(&ctx);
        }
        self.poll_background(&ctx);
        self.poll_lan_share(&ctx);
        self.poll_update_events(&ctx);
        self.poll_cache_cleanup(&ctx);

        if self.show_splash {
            self.handle_keyboard(&ctx, ctx.content_rect().size());
            if self.show_splash
                && (self.splash_started_at.elapsed() < SPLASH_MIN_DURATION
                    || self.tab().is_scanning)
            {
                self.render_splash_overlay(ui);
                return;
            }
            self.show_splash = false;
        }

        let prev_search = self.tab().search_query.clone();

        if self.show_tab_bar && !self.is_fullscreen {
            egui::Panel::top("tab_strip")
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(11, 15, 24))
                        .inner_margin(egui::Margin::symmetric(10, 4)),
                )
                .show(ui, |ui| {
                    self.render_tab_bar(ui, &ctx);
                });
        }

        if self.show_top_toolbar && !self.is_fullscreen {
            egui::Panel::top("top_toolbar")
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(15, 20, 30))
                        .inner_margin(egui::Margin::symmetric(10, 7)),
                )
                .show(ui, |ui| {
                    self.render_top_toolbar(ui, &ctx);
                });
        }

        if self.tab().search_query != prev_search {
            self.tab_mut().rebuild_visible_list(None);
            self.trigger_current_decode();
        }

        if self.show_folder_tree && !self.is_fullscreen {
            let resp = egui::Panel::left("left_folder_tree")
                .resizable(true)
                .default_size(self.folder_tree_width)
                .size_range(170.0..=380.0)
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(18, 24, 36))
                        .inner_margin(egui::Margin::symmetric(8, 8)),
                )
                .show(ui, |ui| {
                    self.render_folder_tree_panel(ui, &ctx);
                });
            let w = resp.response.rect.width();
            if w >= 170.0 {
                self.folder_tree_width = w.clamp(170.0, 380.0);
            }
        }

        if self.show_inspector && !self.is_fullscreen {
            let resp = egui::Panel::right("right_inspector")
                .resizable(true)
                .default_size(self.inspector_width)
                .min_size(230.0)
                .max_size(600.0)
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(14, 19, 29))
                        .inner_margin(egui::Margin::symmetric(10, 10)),
                )
                .show(ui, |ui| {
                    self.render_right_inspector(ui);
                });
            let w = resp.response.rect.width();
            if w >= 230.0 {
                self.inspector_width = w.clamp(230.0, 600.0);
            }
        }

        let show_filmstrip_panel = self.show_filmstrip && self.view_mode != ViewMode::Grid;
        if show_filmstrip_panel && !self.is_fullscreen {
            let resp = egui::Panel::bottom("bottom_filmstrip")
                .resizable(true)
                .default_size(self.filmstrip_height)
                .min_size(84.0)
                .max_size(260.0)
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(12, 16, 25))
                        .inner_margin(egui::Margin::symmetric(8, 4)),
                )
                .show(ui, |ui| {
                    self.render_filmstrip(ui);
                });
            let h = resp.response.rect.height();
            if h >= 84.0 {
                self.filmstrip_height = h.clamp(84.0, 260.0);
            }
        }

        let approx_vp = Vec2::new(
            (ctx.content_rect().width()
                - if self.show_folder_tree && !self.is_fullscreen {
                    self.folder_tree_width + 5.0
                } else {
                    0.0
                }
                - if self.show_inspector && !self.is_fullscreen {
                    self.inspector_width + 5.0
                } else {
                    0.0
                })
            .max(320.0),
            (ctx.content_rect().height()
                - if self.is_fullscreen {
                    0.0
                } else if show_filmstrip_panel {
                    self.filmstrip_height + 134.0
                } else {
                    134.0
                })
            .max(240.0),
        );

        if self.show_action_dock && !self.is_fullscreen {
            egui::Panel::bottom("action_dock")
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(15, 20, 31))
                        .inner_margin(egui::Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| {
                    self.render_action_dock(ui, approx_vp);
                });
        }

        let mut actual_vp = approx_vp;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_rgb(10, 13, 20)))
            .show(ui, |ui| match self.view_mode {
                ViewMode::Loupe | ViewMode::Compare | ViewMode::MultiCompare => {
                    actual_vp = self.render_loupe_or_compare(ui);
                }
                ViewMode::Grid => {
                    actual_vp = ui.available_size();
                    self.render_grid_view(ui);
                }
            });
        if self.is_fullscreen {
            self.render_fullscreen_overlays(&ctx);
        }

        self.handle_keyboard(&ctx, actual_vp);
        self.render_modals(&ctx, frame);
        let mut closing = ctx.input(|i| i.viewport().close_requested());
        if self.exit_after_export && !self.is_exporting {
            self.exit_after_export = false;
            self.allow_close_with_active_export = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            closing = true;
        }
        if closing && self.is_exporting && !self.allow_close_with_active_export {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.show_close_during_export_modal = true;
            closing = false;
        }
        self.sync_user_profile(&ctx, closing);
        if closing {
            self.flush_all_sessions();
        }

        if self.show_close_during_export_modal {
            let mut open = true;
            egui::Window::new("Export in Progress")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(&ctx, |ui| {
                    ui.label("An export is currently in progress. What would you like to do?");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.show_close_during_export_modal = false;
                            self.exit_after_export = false;
                        }
                        if ui.button("Abort & Exit").clicked() {
                            self.show_close_during_export_modal = false;
                            self.exit_after_export = false;
                            self.allow_close_with_active_export = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui.button("Complete & Exit").clicked() {
                            self.show_close_during_export_modal = false;
                            self.exit_after_export = true;
                            self.set_toast("Will exit once export completes.", false);
                        }
                    });
                });
            if !open {
                self.show_close_during_export_modal = false;
            }
        }

        if let Some(toast) = &self.toast {
            if Instant::now() < toast.expires_at {
                egui::Area::new(egui::Id::unique("toast_banner"))
                    .order(egui::Order::Tooltip)
                    .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 76.0))
                    .show(&ctx, |ui| {
                        let bg = if toast.is_error {
                            Color32::from_rgb(127, 29, 29)
                        } else {
                            Color32::from_rgb(15, 45, 65)
                        };
                        egui::Frame::new()
                            .fill(bg)
                            .corner_radius(CornerRadius::same(8))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(56, 189, 248)))
                            .inner_margin(egui::Margin::symmetric(14, 7))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&toast.message).color(Color32::WHITE),
                                    )
                                    .extend(),
                                );
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(120));
            } else {
                self.toast = None;
            }
        }
    }

    fn on_exit(&mut self) {
        self.flush_all_sessions();
        self.profile.last_opened_folders =
            self.tabs.iter().filter_map(|t| t.folder.clone()).collect();
        self.profile.last_opened_files = self
            .tabs
            .iter()
            .filter(|t| t.folder.is_some())
            .map(|t| {
                t.selected_entry()
                    .map(|e| e.file_name.clone())
                    .or_else(|| t.pending_select_file.clone())
            })
            .collect();
        self.profile.active_folder_index = self.active_tab_idx;
        let _ = save_user_profile(&self.profile);
    }
}

fn sync_section_open_state(
    states: &mut BTreeMap<String, bool>,
    ctx: &egui::Context,
    header_id: egui::Id,
    key: &str,
    fallback: bool,
) {
    let now_open = egui::collapsing_header::CollapsingState::load(ctx, header_id)
        .map(|state| state.is_open())
        .unwrap_or(fallback);
    if states.get(key).copied() != Some(now_open) {
        states.insert(key.to_string(), now_open);
    }
}

fn default_test_images_folder() -> Option<PathBuf> {
    let local = PathBuf::from("resources/test-images");
    if local.is_dir() {
        return Some(local);
    }
    None
}

fn dedupe_export_paths(jobs: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::with_capacity(jobs.len());
    for (src, dst) in jobs {
        let mut candidate = dst.clone();
        if !seen.insert(candidate.clone()) {
            let parent = dst.parent().map(Path::to_path_buf).unwrap_or_default();
            let stem = dst
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("export")
                .to_string();
            let ext = dst.extension().and_then(|s| s.to_str());
            let mut n = 2usize;
            loop {
                let name = match ext {
                    Some(e) if !e.is_empty() => format!("{stem}_{n}.{e}"),
                    _ => format!("{stem}_{n}"),
                };
                candidate = parent.join(name);
                if seen.insert(candidate.clone()) {
                    break;
                }
                n += 1;
            }
        }
        out.push((src, candidate));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawsuite_pick_core::model::ExifSummary;

    fn make_test_entry(id: u64, name: &str, flag: CullFlag) -> ImageEntry {
        ImageEntry {
            id,
            path: PathBuf::from(format!("C:/photos/{name}")),
            file_name: name.to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size: 1000,
            modified_epoch_secs: 0,
            exif: ExifSummary::default(),
            exif_loaded: true,
            flag,
            rating: 0,
        }
    }

    fn render_persisted_header(
        ctx: &egui::Context,
        states: &mut BTreeMap<String, bool>,
        events: Vec<egui::Event>,
    ) -> Rect {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut header_rect = Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            let fallback = true;
            let response = egui::CollapsingHeader::new("Details")
                .id_salt(("persisted_section", "details"))
                .default_open(states.get("details").copied().unwrap_or(fallback))
                .show(ui, |_| {});
            header_rect = response.header_response.rect;
            sync_section_open_state(
                states,
                ui.ctx(),
                response.header_response.id,
                "details",
                fallback,
            );
        });
        output.textures_delta.clear();
        header_rect
    }

    #[test]
    fn collapsing_header_toggle_persists_from_the_header_widget_id() {
        let ctx = egui::Context::default();
        let mut states = BTreeMap::new();
        let header_rect = render_persisted_header(&ctx, &mut states, Vec::new());
        assert_eq!(states.get("details"), Some(&true));

        let pointer = header_rect.center();
        let _ = render_persisted_header(
            &ctx,
            &mut states,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = render_persisted_header(
            &ctx,
            &mut states,
            vec![egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );

        assert_eq!(states.get("details"), Some(&false));
    }

    #[test]
    fn retain_after_trash_preserves_surviving_selection_across_shifts() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Rejected),
            make_test_entry(2, "B.ARW", CullFlag::Rejected),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Rejected),
            make_test_entry(5, "E.ARW", CullFlag::Picked),
        ];
        tab.rebuild_visible_list(None);
        tab.selected_visible_pos = 2; // C.ARW

        let moved: HashSet<PathBuf> = [
            PathBuf::from("C:/photos/A.ARW"),
            PathBuf::from("C:/photos/B.ARW"),
            PathBuf::from("C:/photos/D.ARW"),
        ]
        .into_iter()
        .collect();
        tab.retain_after_trash(&moved);

        assert_eq!(tab.all_entries.len(), 2);
        assert_eq!(
            tab.selected_entry().map(|e| e.file_name.as_str()),
            Some("C.ARW")
        );
        assert_eq!(tab.selected_visible_pos, 0);
    }

    #[test]
    fn retain_after_trash_advances_to_next_when_selected_is_trashed() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Rejected),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);
        tab.selected_visible_pos = 1; // B.ARW

        let moved: HashSet<PathBuf> = [PathBuf::from("C:/photos/B.ARW")].into_iter().collect();
        tab.retain_after_trash(&moved);

        assert_eq!(
            tab.selected_entry().map(|e| e.file_name.as_str()),
            Some("C.ARW")
        );
        assert_eq!(tab.selected_visible_pos, 1);
    }

    #[test]
    fn retain_after_trash_picks_nearest_surviving_when_batch_deletes_around_selection() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Rejected),
            make_test_entry(2, "B.ARW", CullFlag::Rejected),
            make_test_entry(3, "C.ARW", CullFlag::Rejected),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
            make_test_entry(5, "E.ARW", CullFlag::Unmarked),
            make_test_entry(6, "F.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);
        tab.selected_visible_pos = 2; // C.ARW

        let moved: HashSet<PathBuf> = [
            PathBuf::from("C:/photos/A.ARW"),
            PathBuf::from("C:/photos/B.ARW"),
            PathBuf::from("C:/photos/C.ARW"),
        ]
        .into_iter()
        .collect();
        tab.retain_after_trash(&moved);

        // Nearest surviving image to C (pos 2) is D (pos 3 -> now index 0), not F (index 2).
        assert_eq!(
            tab.selected_entry().map(|e| e.file_name.as_str()),
            Some("D.ARW")
        );
        assert_eq!(tab.selected_visible_pos, 0);

        // When trailing items are deleted, step backward to nearest surviving item.
        let mut tab2 = FolderTab::new(2, None);
        tab2.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Picked),
            make_test_entry(2, "B.ARW", CullFlag::Rejected),
            make_test_entry(3, "C.ARW", CullFlag::Rejected),
            make_test_entry(4, "D.ARW", CullFlag::Rejected),
        ];
        tab2.rebuild_visible_list(None);
        tab2.selected_visible_pos = 2; // C.ARW
        let moved2: HashSet<PathBuf> = [
            PathBuf::from("C:/photos/B.ARW"),
            PathBuf::from("C:/photos/C.ARW"),
            PathBuf::from("C:/photos/D.ARW"),
        ]
        .into_iter()
        .collect();
        tab2.retain_after_trash(&moved2);
        assert_eq!(
            tab2.selected_entry().map(|e| e.file_name.as_str()),
            Some("A.ARW")
        );
        assert_eq!(tab2.selected_visible_pos, 0);
    }

    #[test]
    fn filmstrip_card_rect_computes_offscreen_selected_position() {
        let strip_min = Pos2::new(10.0, 20.0);
        let rect = filmstrip_card_rect(strip_min, 500, 100.0, 80.0, 8.0);
        assert_eq!(rect.min.x, 10.0 + 500.0 * 108.0);
        assert_eq!(rect.min.y, 23.0);
        assert_eq!(rect.width(), 100.0);
        assert_eq!(rect.height(), 80.0);
    }

    fn simulate_step(tab: &mut FolderTab, delta: isize) {
        let len = tab.visible_indices.len();
        if len > 0 {
            tab.selected_visible_pos =
                (tab.selected_visible_pos as isize + delta).clamp(0, len as isize - 1) as usize;
        }
    }

    #[test]
    fn flag_reject_and_pick_auto_advance_when_enabled() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);
        assert_eq!(tab.selected_visible_pos, 0);

        let (rebuilt, step) = tab.apply_flag(CullFlag::Rejected, true);
        assert!(!rebuilt);
        assert!(step);
        simulate_step(&mut tab, 1);
        assert_eq!(tab.all_entries[0].flag, CullFlag::Rejected);
        assert_eq!(tab.selected_visible_pos, 1);

        let (rebuilt, step) = tab.apply_flag(CullFlag::Picked, true);
        assert!(!rebuilt);
        assert!(step);
        simulate_step(&mut tab, 1);
        assert_eq!(tab.all_entries[1].flag, CullFlag::Picked);
        assert_eq!(tab.selected_visible_pos, 2);

        // At last item, step clamps cleanly without panic.
        let (_, step) = tab.apply_flag(CullFlag::Rejected, true);
        assert!(step);
        simulate_step(&mut tab, 1);
        assert_eq!(tab.selected_visible_pos, 2);
    }

    #[test]
    fn flag_does_not_auto_advance_when_disabled() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);

        let (rebuilt, step) = tab.apply_flag(CullFlag::Rejected, false);
        assert!(!rebuilt);
        assert!(!step);
        assert_eq!(tab.all_entries[0].flag, CullFlag::Rejected);
        assert_eq!(tab.selected_visible_pos, 0);
    }

    #[test]
    fn flag_in_unmarked_filter_advances_to_next_unmarked() {
        let mut tab = FolderTab::new(1, None);
        tab.filter_mode = FilterMode::Unmarked;
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);
        assert_eq!(
            tab.selected_entry().map(|e| e.file_name.as_str()),
            Some("A.ARW")
        );

        let (rebuilt, step) = tab.apply_flag(CullFlag::Rejected, true);
        assert!(rebuilt);
        assert!(!step);
        assert_eq!(tab.visible_indices.len(), 2);
        assert_eq!(
            tab.selected_entry().map(|e| e.file_name.as_str()),
            Some("B.ARW")
        );
    }

    #[test]
    fn rating_auto_advances_for_nonzero_and_stays_for_zero() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);

        // Rating 0 clears stars without advancing.
        let (rebuilt, step) = tab.apply_rating(0, true);
        assert!(!rebuilt);
        assert!(!step);
        assert_eq!(tab.selected_visible_pos, 0);

        // Rating 4 advances when auto_advance is true.
        let (rebuilt, step) = tab.apply_rating(4, true);
        assert!(!rebuilt);
        assert!(step);
        simulate_step(&mut tab, 1);
        assert_eq!(tab.all_entries[0].rating, 4);
        assert_eq!(tab.selected_visible_pos, 1);

        // Rating 5 does not advance when auto_advance is false.
        let (rebuilt, step) = tab.apply_rating(5, false);
        assert!(!rebuilt);
        assert!(!step);
        assert_eq!(tab.all_entries[1].rating, 5);
        assert_eq!(tab.selected_visible_pos, 1);
    }

    #[test]
    fn main_decode_tier_stays_preview_unless_full_res_on_zoom_enabled() {
        assert_eq!(
            compute_main_decode_tier(false, false, false, 2.5),
            DecodeTier::Preview
        );
        assert_eq!(
            compute_main_decode_tier(false, true, true, 1.0),
            DecodeTier::Preview
        );
        assert_eq!(
            compute_main_decode_tier(false, true, false, 2.5),
            DecodeTier::FullRes
        );
        assert_eq!(
            compute_main_decode_tier(true, false, true, 1.0),
            DecodeTier::FullRaw
        );
    }

    #[test]
    fn filmstrip_scrollbar_style_is_non_floating_and_always_visible() {
        let mut style = egui::Style::default();
        configure_always_visible_scrollbar(&mut style);
        assert!(!style.spacing.scroll.floating);
        assert!(style.spacing.scroll.bar_width >= 10.0);
        assert!(style.spacing.scroll.dormant_background_opacity >= 0.3);
        assert!(style.spacing.scroll.dormant_handle_opacity >= 0.7);
    }

    #[test]
    fn filmstrip_card_height_leaves_room_for_non_floating_scrollbar() {
        for avail in [80.0_f32, 110.0, 150.0, 220.0] {
            let card_h = filmstrip_card_height(avail);
            // card_h + 4px padding + ~14px non-floating scrollbar must fit inside avail
            assert!(
                card_h + 18.0 <= avail,
                "card_h={card_h} overflows avail={avail}"
            );
        }
    }

    #[test]
    fn filmstrip_step_changed_triggers_resync_on_resize() {
        assert!(filmstrip_step_changed(0.0, 108.0));
        assert!(!filmstrip_step_changed(108.0, 108.2));
        assert!(filmstrip_step_changed(108.0, 140.0));
    }

    #[test]
    fn multiselect_applies_flags_and_ratings_to_all_selected_items() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);

        // Plain click on 0, then Shift+Click on 2 selects A, B, C
        tab.select_with_modifiers(0, egui::Modifiers::NONE);
        tab.select_with_modifiers(
            2,
            egui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(tab.selected_paths.len(), 3);

        // Bulk pick & star
        let (_, step) = tab.apply_flag(CullFlag::Picked, true);
        assert!(!step);
        assert_eq!(tab.all_entries[0].flag, CullFlag::Picked);
        assert_eq!(tab.all_entries[1].flag, CullFlag::Picked);
        assert_eq!(tab.all_entries[2].flag, CullFlag::Picked);
        assert_eq!(tab.all_entries[3].flag, CullFlag::Unmarked);

        let (_, step) = tab.apply_rating(4, true);
        assert!(!step);
        assert_eq!(tab.all_entries[0].rating, 4);
        assert_eq!(tab.all_entries[1].rating, 4);
        assert_eq!(tab.all_entries[2].rating, 4);
        assert_eq!(tab.all_entries[3].rating, 0);

        // Ctrl+Click toggles item 1 off, leaving A and C selected
        tab.select_with_modifiers(
            1,
            egui::Modifiers {
                command: true,
                ctrl: true,
                ..Default::default()
            },
        );
        assert_eq!(tab.selected_paths.len(), 2);
        tab.apply_flag(CullFlag::Rejected, false);
        assert_eq!(tab.all_entries[0].flag, CullFlag::Rejected);
        assert_eq!(tab.all_entries[1].flag, CullFlag::Picked);
        assert_eq!(tab.all_entries[2].flag, CullFlag::Rejected);
    }

    #[test]
    fn shift_arrow_extend_selection_grows_shrinks_and_crosses_anchor() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
        ];
        let pa = tab.all_entries[0].path.clone();
        let pb = tab.all_entries[1].path.clone();
        let pc = tab.all_entries[2].path.clone();
        let pd = tab.all_entries[3].path.clone();
        tab.rebuild_visible_list(None);

        // Plain-step onto B: anchor and active position both at B.
        tab.select_with_modifiers(1, egui::Modifiers::NONE);
        assert_eq!(tab.selected_paths.len(), 1);

        // Shift+→ extends the range from the anchor.
        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_visible_pos, 2);
        assert!(tab.selected_paths.contains(&pb));
        assert!(tab.selected_paths.contains(&pc));
        assert!(!tab.selected_paths.contains(&pd));

        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 3);

        // Already at the last thumbnail: clamped, selection unchanged.
        assert!(!tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 3);

        // Shift+← shrinks the range back toward (and past) the anchor.
        assert!(tab.extend_selection_by(-1));
        assert_eq!(tab.selected_paths.len(), 2);
        assert!(tab.extend_selection_by(-1));
        assert_eq!(tab.selected_paths.len(), 1);
        assert!(tab.selected_paths.contains(&pb));

        assert!(tab.extend_selection_by(-1));
        assert_eq!(tab.selected_visible_pos, 0);
        assert_eq!(tab.selected_paths.len(), 2);
        assert!(tab.selected_paths.contains(&pa));
        assert!(tab.selected_paths.contains(&pb));

        assert!(!tab.extend_selection_by(-1));
    }

    #[test]
    fn shift_arrow_from_fresh_tab_without_prior_selection_grows_range() {
        // Regression: on a freshly opened folder no click/plain step has set an
        // anchor yet. Repeated Shift+→ must keep growing the range from the
        // opening thumbnail; previously the unresolved anchor fell back to the
        // current position on every press, keeping only the latest 2 selected.
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
        ];
        let pa = tab.all_entries[0].path.clone();
        tab.rebuild_visible_list(None);
        assert!(tab.selection_anchor_path.is_none());
        assert!(tab.selected_paths.is_empty());

        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 2);
        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 3);
        assert!(tab.selected_paths.contains(&pa));
        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 4);
        assert_eq!(tab.selected_visible_pos, 3);

        // Same from a fresh tab via Shift+Click instead of Shift+→.
        let mut tab = FolderTab::new(2, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
        ];
        tab.rebuild_visible_list(None);
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        tab.select_with_modifiers(2, shift);
        assert_eq!(tab.selected_paths.len(), 3);
        tab.select_with_modifiers(3, shift);
        assert_eq!(tab.selected_paths.len(), 4);
    }

    #[test]
    fn shift_anchor_follows_file_across_rebuild() {
        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A.ARW", CullFlag::Unmarked),
            make_test_entry(2, "B.ARW", CullFlag::Unmarked),
            make_test_entry(3, "C.ARW", CullFlag::Unmarked),
            make_test_entry(4, "D.ARW", CullFlag::Unmarked),
        ];
        let pa = tab.all_entries[0].path.clone();
        let pb = tab.all_entries[1].path.clone();
        let pc = tab.all_entries[2].path.clone();
        tab.rebuild_visible_list(None);

        // Anchor on B, then a rebuild prepends a file (B moves to position 2).
        tab.select_with_modifiers(1, egui::Modifiers::NONE);
        tab.all_entries
            .insert(0, make_test_entry(0, "X.ARW", CullFlag::Unmarked));
        tab.rebuild_visible_list(Some("B.ARW"));
        assert_eq!(tab.selected_visible_pos, 2);

        // Extending must range from B (now at 2), not from the stale index 1.
        assert!(tab.extend_selection_by(1));
        assert_eq!(tab.selected_paths.len(), 2);
        assert!(tab.selected_paths.contains(&pb));
        assert!(tab.selected_paths.contains(&pc));
        assert!(!tab.selected_paths.contains(&pa));
    }

    #[test]
    fn stacked_grouping_collapses_to_best_and_expands_contiguously() {
        use rawsuite_pick_core::{DuplicateGroup, GroupAssignment};

        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "A1.ARW", CullFlag::Unmarked),
            make_test_entry(2, "SINGLE.ARW", CullFlag::Unmarked),
            make_test_entry(3, "A2_BEST.ARW", CullFlag::Unmarked),
        ];
        let mut assignments = HashMap::new();
        assignments.insert(
            tab.all_entries[0].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 2,
                is_best: false,
                composite_score: 60.0,
            },
        );
        assignments.insert(
            tab.all_entries[2].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 1,
                is_best: true,
                composite_score: 90.0,
            },
        );
        tab.grouping_result = Some(GroupingResult {
            groups: vec![DuplicateGroup {
                id: GroupId(1),
                member_paths: vec![
                    tab.all_entries[2].path.clone(),
                    tab.all_entries[0].path.clone(),
                ],
                best_path: tab.all_entries[2].path.clone(),
                scores: Vec::new(),
            }],
            assignments,
            total_analyzed: 3,
            grouped_images: 2,
            cancelled: false,
        });

        // Collapsed: only SINGLE.ARW and A2_BEST.ARW (#1) are visible
        tab.stack_groups = true;
        tab.rebuild_visible_list(None);
        assert_eq!(tab.visible_indices, vec![2, 1].into_iter().rev().collect::<Vec<_>>()); // [1, 2]

        // Expanded: G1 members are placed contiguously (#1 then #2)
        tab.expanded_stacks.insert(GroupId(1));
        tab.rebuild_visible_list(None);
        assert_eq!(tab.visible_indices, vec![2, 0, 1]);
    }

    #[test]
    fn pick_best_includes_ungrouped_singles_when_enabled() {
        use rawsuite_pick_core::{DuplicateGroup, GroupAssignment};

        let mut entries = vec![
            make_test_entry(1, "G1_SOFT.ARW", CullFlag::Unmarked),
            make_test_entry(2, "G1_BEST.ARW", CullFlag::Unmarked),
            make_test_entry(3, "STANDALONE.ARW", CullFlag::Unmarked),
        ];
        let mut assignments = HashMap::new();
        assignments.insert(
            entries[0].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 2,
                is_best: false,
                composite_score: 55.0,
            },
        );
        assignments.insert(
            entries[1].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 1,
                is_best: true,
                composite_score: 92.0,
            },
        );
        let grouping = GroupingResult {
            groups: vec![DuplicateGroup {
                id: GroupId(1),
                member_paths: vec![entries[1].path.clone(), entries[0].path.clone()],
                best_path: entries[1].path.clone(),
                scores: Vec::new(),
            }],
            assignments,
            total_analyzed: 3,
            grouped_images: 2,
            cancelled: false,
        };

        let (g_cnt, s_cnt) = apply_group_top_n_and_single_picks(&mut entries, &grouping, 1, false);
        assert_eq!((g_cnt, s_cnt), (1, 0));
        assert_eq!(entries[0].flag, CullFlag::Unmarked);
        assert_eq!(entries[1].flag, CullFlag::Picked);
        assert_eq!(entries[2].flag, CullFlag::Unmarked);

        entries[1].flag = CullFlag::Unmarked;
        let (g_cnt, s_cnt) = apply_group_top_n_and_single_picks(&mut entries, &grouping, 1, true);
        assert_eq!((g_cnt, s_cnt), (1, 1));
        assert_eq!(entries[0].flag, CullFlag::Unmarked);
        assert_eq!(entries[1].flag, CullFlag::Picked);
        assert_eq!(entries[2].flag, CullFlag::Picked);

        // Top-2 pick marks both rank 1 and rank 2
        for e in &mut entries {
            e.flag = CullFlag::Unmarked;
        }
        let (g_cnt, s_cnt) = apply_group_top_n_and_single_picks(&mut entries, &grouping, 2, false);
        assert_eq!((g_cnt, s_cnt), (2, 0));
        assert_eq!(entries[0].flag, CullFlag::Picked);
        assert_eq!(entries[1].flag, CullFlag::Picked);
        assert_eq!(entries[2].flag, CullFlag::Unmarked);
    }

    #[test]
    fn collapsed_stack_survives_filter_when_best_does_not_match() {
        use rawsuite_pick_core::{DuplicateGroup, GroupAssignment};

        let mut tab = FolderTab::new(1, None);
        tab.all_entries = vec![
            make_test_entry(1, "G1_PICKED_RANK2.ARW", CullFlag::Picked),
            make_test_entry(2, "G1_UNMARKED_BEST.ARW", CullFlag::Unmarked),
        ];
        let mut assignments = HashMap::new();
        assignments.insert(
            tab.all_entries[0].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 2,
                is_best: false,
                composite_score: 70.0,
            },
        );
        assignments.insert(
            tab.all_entries[1].path.clone(),
            GroupAssignment {
                group_id: GroupId(1),
                rank: 1,
                is_best: true,
                composite_score: 90.0,
            },
        );
        tab.grouping_result = Some(GroupingResult {
            groups: vec![DuplicateGroup {
                id: GroupId(1),
                member_paths: vec![
                    tab.all_entries[1].path.clone(),
                    tab.all_entries[0].path.clone(),
                ],
                best_path: tab.all_entries[1].path.clone(),
                scores: Vec::new(),
            }],
            assignments,
            total_analyzed: 2,
            grouped_images: 2,
            cancelled: false,
        });
        tab.stack_groups = true;
        tab.filter_mode = FilterMode::Picked;
        tab.rebuild_visible_list(None);
        assert_eq!(tab.visible_indices, vec![0]);
    }

    #[test]
    fn truncate_middle_handles_utf8_and_boundaries() {
        assert_eq!(truncate_middle("DSC001.ARW", 10), "DSC001.ARW");
        assert_eq!(truncate_middle("DSC001.ARW", 5), "DSC001.ARW");
        assert_eq!(truncate_middle("very_long_filename.ARW", 12), "very...e.ARW");
        assert_eq!(truncate_middle("αβγδεζηθικ", 7), "αβ...ικ");
    }

    #[test]
    fn dedupe_export_paths_suffixes_collisions() {
        let jobs = vec![
            (PathBuf::from("a/DSC001.ARW"), PathBuf::from("out/DSC001.jpg")),
            (PathBuf::from("b/DSC001.ARW"), PathBuf::from("out/DSC001.jpg")),
            (PathBuf::from("c/DSC001.ARW"), PathBuf::from("out/DSC001.jpg")),
            (PathBuf::from("d/DSC002.ARW"), PathBuf::from("out/DSC002.jpg")),
        ];
        let deduped = dedupe_export_paths(jobs);
        let outs: Vec<_> = deduped.into_iter().map(|(_, dst)| dst).collect();
        assert_eq!(
            outs,
            vec![
                PathBuf::from("out/DSC001.jpg"),
                PathBuf::from("out/DSC001_2.jpg"),
                PathBuf::from("out/DSC001_3.jpg"),
                PathBuf::from("out/DSC002.jpg"),
            ]
        );
    }
}
