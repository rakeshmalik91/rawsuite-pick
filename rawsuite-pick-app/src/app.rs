//! RawSuite: Pick main GUI application: splash screen, multi-tab folder workspace, single-instance
//! IPC handling, GPU darkroom viewport, virtualized filmstrip/grid, large Flag/Reject/Star
//! controls, and Recycle-Bin-safe trash modal.

use rawsuite_pick_io::batch_tools::{
    execute_rename_plan, find_exact_duplicates, plan_date_taken_renames, DuplicateScanResult,
};
use rawsuite_pick_gpu::gpu_canvas::{
    GpuImageKey, GpuUploaderHandle, GpuViewportState, InspectionSettings, ViewportPaintCallback,
    MAX_MAIN_VRAM_BYTES,
};
use rawsuite_pick_core::model::{
    CullFlag, DecodeTier, DecodedFrame, FilterMode, FocusPoint, ImageEntry, ImageStats,
    MemoryBudgetStats, SortMode, TrashBatchKind, TrashLogEntry, ViewMode,
};
use rawsuite_pick_io::persistence::{
    apply_session_to_entries, autodetect_rawsuite_develop_path, autodetect_lightroom_path,
    export_xmp_sidecars, load_folder_session, save_folder_session, save_user_profile, AppPaths,
    ThumbDoubleClickTarget, UserProfile,
};
use rawsuite_pick_io::pipeline::{ImagePipeline, PipelineEvent, MAX_MAIN_RAM_BYTES, MAX_THUMB_RAM_BYTES};
use rawsuite_pick_io::scanner::{scan_folder_fast, sort_entries};
use crate::single_instance::{IpcCommand, SingleInstanceGuard};
use rawsuite_pick_io::trash_ops::{
    collect_trash_targets, move_paths_to_trash_with_progress, TrashOutcome,
};
use crossbeam_channel::{unbounded, Receiver};
use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use lru::LruCache;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const APP_ICON_512: &[u8] = include_bytes!("../../resources/icons/rawsuite-pick-512.png");
const SPLASH_MIN_DURATION: Duration = Duration::from_millis(1250);
const PREVIEW_MAX_EDGE: u32 = 3200;
const THUMB_MAX_EDGE: u32 = 320;
const MAX_GPU_THUMB_UPLOADS_PER_FRAME: usize = 6;
const UI_THUMB_TEX_CAP: usize = 450;

enum ThumbContextAction {
    SetFlag(usize, CullFlag),
    SetRating(usize, u8),
    PinCompare(PathBuf, String),
    EditInRawSuiteDevelop(PathBuf),
    EditInLightroom(PathBuf),
    OpenContainingFolder(PathBuf),
    TrashSingle(usize, PathBuf),
}

fn open_containing_folder(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg("/select,")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

fn render_thumb_context_menu(
    ui: &mut egui::Ui,
    entry_idx: usize,
    entry: &ImageEntry,
    out: &mut Option<ThumbContextAction>,
) {
    ui.label(RichText::new(&entry.file_name).strong().size(12.0));
    ui.separator();
    if ui.button("✓ Flag / Pick  [P]").clicked() {
        *out = Some(ThumbContextAction::SetFlag(entry_idx, CullFlag::Picked));
        ui.close();
    }
    if ui.button("✕ Reject  [X]").clicked() {
        *out = Some(ThumbContextAction::SetFlag(entry_idx, CullFlag::Rejected));
        ui.close();
    }
    if ui.button("○ Unmark  [U]").clicked() {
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
    if ui.button("🎨 Open in RawSuite: Develop").clicked() {
        *out = Some(ThumbContextAction::EditInRawSuiteDevelop(entry.path.clone()));
        ui.close();
    }
    if ui.button("🎨 Open in Lightroom").clicked() {
        *out = Some(ThumbContextAction::EditInLightroom(entry.path.clone()));
        ui.close();
    }
    if ui.button("📂 Open Containing Folder").clicked() {
        *out = Some(ThumbContextAction::OpenContainingFolder(entry.path.clone()));
        ui.close();
    }
    ui.separator();
    if ui
        .button(
            RichText::new("🗑 Move to Recycle Bin").color(Color32::from_rgb(248, 113, 113)),
        )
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
}

struct ActiveToolJob {
    label: &'static str,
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
}

struct EditorLaunchState {
    editor_name: String,
    image_name: String,
    started_at: Instant,
    child: Option<std::process::Child>,
}

struct FolderTab {
    id: u64,
    title: String,
    folder: Option<PathBuf>,
    recursive_scan: bool,
    is_scanning: bool,
    pending_select_file: Option<String>,
    all_entries: Vec<ImageEntry>,
    visible_indices: Vec<usize>,
    selected_visible_pos: usize,
    nav_direction: isize,
    filter_mode: FilterMode,
    sort_mode: SortMode,
    search_query: String,
    duplicate_paths: HashSet<PathBuf>,
    trash_history: Vec<TrashLogEntry>,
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
        Self {
            id,
            title,
            folder,
            recursive_scan: false,
            is_scanning: false,
            pending_select_file: None,
            all_entries: Vec::new(),
            visible_indices: Vec::new(),
            selected_visible_pos: 0,
            nav_direction: 1,
            filter_mode: FilterMode::All,
            sort_mode: SortMode::FileName,
            search_query: String::new(),
            duplicate_paths: HashSet::new(),
            trash_history: Vec::new(),
            session_dirty: false,
            last_session_save: Instant::now(),
        }
    }

    fn selected_entry(&self) -> Option<&ImageEntry> {
        let idx = *self.visible_indices.get(self.selected_visible_pos)?;
        self.all_entries.get(idx)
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
        self.visible_indices = self
            .all_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.filter_mode.matches(e.flag, e.rating))
            .filter(|(_, e)| q.is_empty() || e.file_name.to_ascii_lowercase().contains(&q))
            .map(|(idx, _)| idx)
            .collect();

        if self.visible_indices.is_empty() {
            self.selected_visible_pos = 0;
            return;
        }

        if let Some(name) = prev_name {
            if let Some(pos) = self
                .visible_indices
                .iter()
                .position(|&idx| self.all_entries[idx].file_name == name)
            {
                self.selected_visible_pos = pos;
                return;
            }
        }
        self.selected_visible_pos = self.selected_visible_pos.min(self.visible_indices.len() - 1);
    }

    fn retain_after_trash(&mut self, moved_set: &HashSet<PathBuf>) {
        let prev_selected_name = self.selected_entry().map(|e| e.file_name.clone());
        self.all_entries.retain(|e| !moved_set.contains(&e.path));
        self.duplicate_paths.retain(|p| !moved_set.contains(p));
        self.session_dirty = true;
        self.rebuild_visible_list(prev_selected_name.as_deref());
    }

    /// Updates the selected entry's flag and returns `(rebuilt_filter, should_step_next)`.
    fn apply_flag(&mut self, flag: CullFlag, auto_advance: bool) -> (bool, bool) {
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

    /// Updates the selected entry's star rating and returns `(rebuilt_filter, should_step_next)`.
    fn apply_rating(&mut self, rating: u8, auto_advance: bool) -> (bool, bool) {
        let Some(all_idx) = self.selected_all_index() else {
            return (false, false);
        };
        if let Some(entry) = self.all_entries.get_mut(all_idx) {
            entry.rating = rating.min(5);
            self.session_dirty = true;
        }
        if matches!(self.filter_mode, FilterMode::MinStars(_)) {
            self.rebuild_visible_list(None);
            (true, false)
        } else {
            (false, auto_advance && rating > 0)
        }
    }
}

pub struct RawSuitePickApp {
    app_paths: AppPaths,
    pipeline: ImagePipeline,
    gpu_uploader: Option<GpuUploaderHandle>,
    gpu_summary: String,
    max_gpu_dim: u32,
    _instance_guard: Option<SingleInstanceGuard>,
    ipc_rx: Option<Receiver<IpcCommand>>,

    // Splash screen state
    show_splash: bool,
    splash_started_at: Instant,
    splash_logo: Option<egui::TextureHandle>,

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
    scroll_folder_tree_to_active: bool,
    filmstrip_height: f32,
    last_filmstrip_step_w: f32,
    is_fullscreen: bool,
    show_help_modal: bool,
    show_about_modal: bool,
    show_preferences_modal: bool,
    prefs_tab: PrefsTab,
    rawsuite_develop_path_buf: String,
    lightroom_path_buf: String,
    thumb_double_click_app: ThumbDoubleClickTarget,

    // Viewport zoom / pan / swipe / GPU shader controls
    zoom: f32,
    pan_norm: Vec2,
    fit_mode: bool,
    last_viewport_size: Vec2,
    swipe_accum_x: f32,
    swipe_triggered: bool,
    last_wheel_swipe_at: Instant,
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
    active_decode_error: Option<(PathBuf, String)>,
    scroll_filmstrip_to_selected: bool,

    // Confirmation & Notifications
    pending_trash_modal: Option<PendingTrashModal>,
    active_trash_job: Option<ActiveTrashJob>,
    active_tool_job: Option<ActiveToolJob>,
    rawsuite_develop_launch: Option<EditorLaunchState>,
    last_folder_watch: Instant,
    folder_watch_in_flight: bool,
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
        let pipeline = ImagePipeline::new(
            cc.egui_ctx.clone(),
            Some(app_paths.thumb_cache_dir.clone()),
            THUMB_MAX_EDGE,
        );

        let splash_logo = load_rgba_texture(&cc.egui_ctx, "rawsuite_pick_logo", APP_ICON_512);
        let (scan_tx, scan_rx) = unbounded();

        let view_mode = profile.view_mode;
        let auto_advance = profile.auto_advance;
        let show_tab_bar = profile.show_tab_bar;
        let show_top_toolbar = profile.show_top_toolbar;
        let show_filmstrip = profile.show_filmstrip;
        let show_action_dock = profile.show_action_dock;
        let show_inspector = profile.show_inspector;
        let show_folder_tree = profile.show_folder_tree;
        let show_focus_point = profile.show_focus_point;
        let subject_tracking_zoom = profile.subject_tracking_zoom;
        let inspector_width = profile.inspector_width.clamp(230.0, 600.0);
        let folder_tree_width = profile.folder_tree_width.clamp(170.0, 380.0);
        let filmstrip_height = profile.filmstrip_height.clamp(84.0, 260.0);
        let saved_folders: Vec<PathBuf> = profile
            .last_opened_folders
            .iter()
            .filter(|p| p.is_dir())
            .cloned()
            .collect();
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
        let mut profile = profile;
        profile.rawsuite_develop_path = detected_rawsuite_develop;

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

        let thumb_double_click_app = profile.thumb_double_click_app;
        let load_full_res_on_zoom = profile.load_full_res_on_zoom;

        let mut app = Self {
            app_paths,
            pipeline,
            gpu_uploader,
            gpu_summary,
            max_gpu_dim,
            _instance_guard: instance_guard,
            ipc_rx,
            show_splash: !skip_splash,
            splash_started_at: Instant::now(),
            splash_logo,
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
            scroll_folder_tree_to_active: true,
            filmstrip_height,
            last_filmstrip_step_w: 0.0,
            is_fullscreen: false,
            show_help_modal: false,
            show_about_modal: false,
            show_preferences_modal: false,
            prefs_tab: PrefsTab::ExternalEditors,
            rawsuite_develop_path_buf,
            lightroom_path_buf,
            thumb_double_click_app,
            zoom: 1.0,
            pan_norm: Vec2::ZERO,
            fit_mode: true,
            last_viewport_size: Vec2::new(1000.0, 700.0),
            swipe_accum_x: 0.0,
            swipe_triggered: false,
            last_wheel_swipe_at: Instant::now(),
            full_raw_demosaic: false,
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
            active_decode_error: None,
            scroll_filmstrip_to_selected: false,
            pending_trash_modal: None,
            active_trash_job: None,
            active_tool_job: None,
            rawsuite_develop_launch: None,
            last_folder_watch: Instant::now(),
            folder_watch_in_flight: false,
            toast: None,
        };

        let base_folders = if !saved_folders.is_empty() {
            saved_folders
        } else if initial_folders.is_empty() {
            default_test_images_folder().into_iter().collect()
        } else {
            Vec::new()
        };

        if base_folders.is_empty() && initial_folders.is_empty() {
            let id = app.alloc_tab_id();
            app.tabs.push(FolderTab::new(id, None));
        } else {
            for folder in base_folders {
                app.open_path_tab(folder, false, cc.egui_ctx.clone());
            }
            if !app.tabs.is_empty() {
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
        compute_main_decode_tier(
            self.full_raw_demosaic,
            self.load_full_res_on_zoom,
            self.fit_mode,
            self.zoom,
        )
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
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string());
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
                if self.tabs[existing_idx].is_scanning {
                    self.tabs[existing_idx].pending_select_file = Some(fname);
                } else {
                    self.tabs[existing_idx].rebuild_visible_list(Some(&fname));
                    if existing_idx == self.active_tab_idx && !activate {
                        self.trigger_current_decode();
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
            self.tabs.push(FolderTab::new(id, Some(folder.clone())));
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
        }) {
            if existing_idx != self.active_tab_idx {
                self.activate_tab(existing_idx);
                return;
            }
        }
        let idx = self.active_tab_idx;
        self.flush_tab_session(idx);
        self.start_scan_in_tab(idx, folder, ctx);
        self.activate_tab(idx);
    }

    fn start_scan_in_tab(&mut self, tab_idx: usize, folder: PathBuf, ctx: egui::Context) {
        let recursive = self.tabs[tab_idx].recursive_scan;
        let tab_id = self.tabs[tab_idx].id;
        let title = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| folder.to_string_lossy().to_string());

        let tab = &mut self.tabs[tab_idx];
        tab.title = title;
        tab.folder = Some(folder.clone());
        tab.is_scanning = true;
        tab.all_entries.clear();
        tab.visible_indices.clear();
        tab.duplicate_paths.clear();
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
        self.pending_thumb_frames.clear();
        self.thumbs_loaded_for_tab.clear();
        self.current_frame = None;
        self.active_decode_error = None;
        self.main_is_loading = false;
        self.profile_dirty = true;
        self.reset_viewport_zoom();
        self.scroll_filmstrip_to_selected = true;
        self.thumb_epoch = self.pipeline.reset_active_queues();

        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[idx]
            .visible_indices
            .iter()
            .enumerate()
            .filter_map(|(vis_idx, &entry_idx)| {
                let e = self.tabs[idx].all_entries.get(entry_idx)?;
                Some((vis_idx, e.path.clone(), e.fingerprint()))
            })
            .collect();
        self.pipeline.enqueue_thumbnails(self.thumb_epoch, &thumb_items);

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

    fn poll_background(&mut self, ctx: &egui::Context) {
        // Handle IPC commands from secondary launches (single-instance forwarding).
        if let Some(rx) = &self.ipc_rx {
            let cmds: Vec<IpcCommand> = rx.try_iter().collect();
            for cmd in cmds {
                match cmd {
                    IpcCommand::Focus => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    IpcCommand::OpenFolders(folders) => {
                        self.show_splash = false;
                        for f in folders {
                            self.open_path_tab(f, true, ctx.clone());
                        }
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
                    let session = load_folder_session(&self.app_paths, &folder);
                    apply_session_to_entries(&session, &mut entries);
                    self.tabs[tab_pos].trash_history = session.trash_history;
                    sort_entries(&mut entries, self.tabs[tab_pos].sort_mode);

                    let restore_name = self.tabs[tab_pos]
                        .pending_select_file
                        .take()
                        .or(session.last_selected_file);
                    self.tabs[tab_pos].all_entries = entries;
                    self.tabs[tab_pos].rebuild_visible_list(restore_name.as_deref());

                    if tab_pos == self.active_tab_idx {
                        self.thumbs_loaded_for_tab.clear();
                        self.profile_dirty = true;
                        self.thumb_epoch = self.pipeline.reset_active_queues();
                        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[tab_pos]
                            .visible_indices
                            .iter()
                            .enumerate()
                            .filter_map(|(vis_idx, &entry_idx)| {
                                let e = self.tabs[tab_pos].all_entries.get(entry_idx)?;
                                Some((vis_idx, e.path.clone(), e.fingerprint()))
                            })
                            .collect();
                        self.pipeline.enqueue_thumbnails(self.thumb_epoch, &thumb_items);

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
                    let prev_selected_path = self.tabs[tab_pos]
                        .selected_entry()
                        .map(|e| e.path.clone());

                    let mut existing_map: HashMap<PathBuf, ImageEntry> = self.tabs[tab_pos]
                        .all_entries
                        .drain(..)
                        .map(|e| (e.path.clone(), e))
                        .collect();

                    let session = load_folder_session(&self.app_paths, &folder);
                    let mut new_only: Vec<ImageEntry> = Vec::new();
                    let mut merged: Vec<ImageEntry> = Vec::with_capacity(scanned_entries.len());

                    for entry in scanned_entries {
                        if let Some(old_entry) = existing_map.remove(&entry.path) {
                            merged.push(old_entry);
                        } else {
                            new_only.push(entry);
                        }
                    }

                    if !new_only.is_empty() {
                        apply_session_to_entries(&session, &mut new_only);
                    }
                    let new_exif: Vec<(PathBuf, bool)> =
                        new_only.iter().map(|e| (e.path.clone(), e.is_raw)).collect();
                    merged.extend(new_only);

                    sort_entries(&mut merged, self.tabs[tab_pos].sort_mode);
                    self.tabs[tab_pos].all_entries = merged;
                    self.tabs[tab_pos]
                        .duplicate_paths
                        .retain(|p| new_paths.contains(p));
                    self.tabs[tab_pos].rebuild_visible_list(prev_selected_name.as_deref());

                    if tab_pos == self.active_tab_idx {
                        let thumb_items: Vec<(usize, PathBuf, String)> = self.tabs[tab_pos]
                            .visible_indices
                            .iter()
                            .enumerate()
                            .filter_map(|(vis_idx, &entry_idx)| {
                                let e = self.tabs[tab_pos].all_entries.get(entry_idx)?;
                                if !old_paths.contains(&e.path) {
                                    Some((vis_idx, e.path.clone(), e.fingerprint()))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if !thumb_items.is_empty() {
                            self.pipeline.enqueue_thumbnails(self.thumb_epoch, &thumb_items);
                        }
                        if !new_exif.is_empty() {
                            self.pipeline.enqueue_exif_batches(tab_id, new_exif);
                        }
                        let cur_sel_path = self.tabs[tab_pos]
                            .selected_entry()
                            .map(|e| e.path.clone());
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
        {
            if let Some(tab) = self.tabs.get(self.active_tab_idx) {
                if !tab.is_scanning {
                    if let Some(folder) = tab.folder.clone() {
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
                }
            }
        }

        // Update RawSuite: Develop launch loading state
        if let Some(launch) = &mut self.rawsuite_develop_launch {
            let elapsed = launch.started_at.elapsed();
            let exited_early = launch
                .child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
            if (exited_early && elapsed >= Duration::from_millis(600))
                || elapsed >= Duration::from_secs(3)
            {
                self.rawsuite_develop_launch = None;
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
                PipelineEvent::MainFrameReady { generation: _, frame } => {
                    if let Some(uploader) = &self.gpu_uploader {
                        if frame.tier != DecodeTier::Thumbnail {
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
                    }
                    if let Some(sel) = self.tab().selected_entry() {
                        if sel.path == frame.path {
                            let should_replace = self.current_frame.as_ref().map_or(true, |cur| {
                                cur.path != frame.path || frame.tier >= cur.tier
                            });
                            if should_replace {
                                self.last_main_load_ms = frame.decode_ms;
                                if frame.tier >= self.desired_main_tier() {
                                    self.main_is_loading = false;
                                }
                                self.current_frame = Some(frame.clone());
                                self.active_decode_error = None;
                                if !self.fit_mode && self.subject_tracking_zoom {
                                    self.center_pan_on_focus_point(self.last_viewport_size);
                                }
                            }
                        }
                    }
                    if let Some(pin) = &self.pinned_compare_path {
                        if *pin == frame.path {
                            let should_replace = self.compare_frame.as_ref().map_or(true, |cur| {
                                cur.path != frame.path || frame.tier >= cur.tier
                            });
                            if should_replace {
                                self.compare_frame = Some(frame);
                            }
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
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        let map: HashMap<PathBuf, rawsuite_pick_core::model::ExifSummary> =
                            updates.into_iter().collect();
                        for entry in &mut tab.all_entries {
                            if let Some(exif) = map.get(&entry.path) {
                                entry.exif = exif.clone();
                                entry.exif_loaded = true;
                            }
                        }
                        if tab.sort_mode == SortMode::CaptureTime {
                            sort_entries(&mut tab.all_entries, tab.sort_mode);
                            tab.rebuild_visible_list(None);
                        }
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

        if self.tab().session_dirty && self.tab().last_session_save.elapsed() > Duration::from_secs(2)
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
            let _ = save_folder_session(
                &self.app_paths,
                folder,
                &tab.all_entries,
                &tab.trash_history,
                self.auto_advance,
                last_name,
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
                self.rawsuite_develop_launch = Some(EditorLaunchState {
                    editor_name: "RawSuite: Develop".to_string(),
                    image_name: name.clone(),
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
                self.rawsuite_develop_launch = Some(EditorLaunchState {
                    editor_name: "Lightroom".to_string(),
                    image_name: name.clone(),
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

    fn open_in_configured_double_click_app(&mut self, image_path: &Path) {
        match self.thumb_double_click_app {
            ThumbDoubleClickTarget::RawSuiteDevelop => self.launch_rawsuite_develop(image_path),
            ThumbDoubleClickTarget::Lightroom => self.launch_lightroom(image_path),
            ThumbDoubleClickTarget::LoupeView => self.view_mode = ViewMode::Loupe,
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, fullscreen: bool) {
        self.is_fullscreen = fullscreen;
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
                    if let Some(inner) = vp.inner_rect {
                        if inner.width() >= 300.0 && inner.height() >= 200.0 {
                            next.window_size = [inner.width(), inner.height()];
                        }
                    }
                    if let Some(outer) = vp.outer_rect {
                        next.window_pos = Some([outer.min.x, outer.min.y]);
                    }
                }
            });
        }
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
        next.inspector_width = self.inspector_width;
        next.folder_tree_width = self.folder_tree_width;
        next.filmstrip_height = self.filmstrip_height;
        next.auto_advance = self.auto_advance;
        next.view_mode = self.view_mode;
        next.last_opened_folders = self
            .tabs
            .iter()
            .filter_map(|t| t.folder.clone())
            .collect();
        next.active_folder_index = self.active_tab_idx;

        if next != self.profile {
            self.profile = next;
            self.profile_dirty = true;
        }
        if force_save || (self.profile_dirty && self.last_profile_save.elapsed() > Duration::from_secs(2)) {
            let _ = save_user_profile(&self.profile);
            self.profile_dirty = false;
            self.last_profile_save = Instant::now();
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
        if self
            .compare_frame
            .as_ref()
            .is_none_or(|f| f.tier < tier)
        {
            self.trigger_current_decode();
        }
    }

    fn trigger_current_decode(&mut self) {
        let Some(entry) = self.tab().selected_entry().cloned() else {
            self.current_frame = None;
            self.main_is_loading = false;
            return;
        };

        let tier = self.desired_main_tier();
        self.active_decode_error = None;
        self.main_load_started_at = Instant::now();

        if let Some(cached) = self.pipeline.get_cached_main(&entry.path, tier) {
            self.last_main_load_ms = cached.decode_ms;
            self.main_is_loading = false;
            self.current_frame = Some(cached);
        } else if let Some(preview) = self.pipeline.get_cached_main(&entry.path, DecodeTier::Preview)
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
        if let Some(pin) = &self.pinned_compare_path {
            if self
                .compare_frame
                .as_ref()
                .is_none_or(|f| &f.path != pin || f.tier < tier)
            {
                lookahead.push(pin.clone());
            }
        }
        let tab = self.tab();
        let len = tab.visible_indices.len();
        if len > 1 {
            let offsets: [isize; 5] = if tab.nav_direction >= 0 {
                [1, 2, -1, 3, 4]
            } else {
                [-1, -2, 1, -3, -4]
            };
            for off in offsets {
                let target = tab.selected_visible_pos as isize + off;
                if target >= 0 && (target as usize) < len {
                    let idx = tab.visible_indices[target as usize];
                    lookahead.push(tab.all_entries[idx].path.clone());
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

    fn select_pos(&mut self, new_pos: usize, reset_zoom: bool) {
        if self.tab().visible_indices.is_empty() {
            return;
        }
        let clamped = new_pos.min(self.tab().visible_indices.len() - 1);
        if clamped != self.tab().selected_visible_pos {
            let tab = self.tab_mut();
            tab.nav_direction = if clamped > tab.selected_visible_pos { 1 } else { -1 };
            tab.selected_visible_pos = clamped;
            tab.session_dirty = true;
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
        let next = (self.tab().selected_visible_pos as isize + delta).clamp(0, len as isize - 1)
            as usize;
        self.select_pos(next, false);
    }

    fn reset_viewport_zoom(&mut self) {
        self.zoom = 1.0;
        self.pan_norm = Vec2::ZERO;
        self.fit_mode = true;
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

    fn toggle_100_percent_zoom(&mut self, viewport_size: Vec2) {
        if !self.fit_mode && self.zoom > 1.05 {
            self.reset_viewport_zoom();
            return;
        }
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
            self.trigger_current_decode();
        }
    }

    fn set_current_flag(&mut self, flag: CullFlag) {
        let auto = self.auto_advance;
        let (rebuilt, step_next) = self.tab_mut().apply_flag(flag, auto);
        if rebuilt {
            self.trigger_current_decode();
        } else if step_next {
            self.step_selection(1);
        }
    }

    fn set_current_rating(&mut self, rating: u8) {
        let auto = self.auto_advance;
        let (rebuilt, step_next) = self.tab_mut().apply_rating(rating, auto);
        if rebuilt {
            self.trigger_current_decode();
        } else if step_next {
            self.step_selection(1);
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
            rx,
        });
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
                    if let Some(pin) = &self.pinned_compare_path {
                        if let Some(new_pin) = map.get(pin) {
                            self.pinned_compare_path = Some(new_pin.clone());
                        }
                    }
                    if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
                        {
                            let tab = &mut self.tabs[tab_pos];
                            let prev_sel = tab.selected_entry().map(|e| {
                                map.get(&e.path)
                                    .and_then(|np| np.file_name().map(|n| n.to_string_lossy().to_string()))
                                    .unwrap_or_else(|| e.file_name.clone())
                            });
                            let mut updated_dups = HashSet::new();
                            for dup in &tab.duplicate_paths {
                                updated_dups.insert(map.get(dup).cloned().unwrap_or_else(|| dup.clone()));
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
                                    Some((vis_idx, e.path.clone(), e.fingerprint()))
                                })
                                .collect();
                            self.pipeline.enqueue_thumbnails(self.thumb_epoch, &thumb_items);
                            self.scroll_filmstrip_to_selected = true;
                            self.trigger_current_decode();
                        }
                    }
                    self.set_toast(format!("Renamed {count} file(s) in Date Taken order."), false);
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
            if let Some(rs) = frame_render_state {
                if let Some(gpu_state) =
                    rs.renderer.read().callback_resources.get::<GpuViewportState>()
                {
                    gpu_state.evict_path(p);
                }
            }
        }

        if let Some(tab_pos) = self.tabs.iter().position(|t| t.id == tab_id) {
            {
                let tab = &mut self.tabs[tab_pos];
                tab.retain_after_trash(&moved_set);
                tab.trash_history.insert(0, outcome.log_entry.clone());
                tab.trash_history.truncate(20);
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

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastNotice {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(4),
        });
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context, viewport_size: Vec2) {
        if self.show_splash {
            let dismiss = ctx.input(|i| {
                i.key_pressed(egui::Key::Space)
                    || i.key_pressed(egui::Key::Enter)
                    || i.key_pressed(egui::Key::Escape)
                    || i.pointer.any_click()
            });
            if dismiss {
                self.show_splash = false;
            }
            return;
        }

        if self.pending_trash_modal.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.pending_trash_modal = None;
            }
            return;
        }

        if ctx.egui_wants_keyboard_input() {
            return;
        }

        let input = ctx.input(|i| i.clone());

        if input.modifiers.ctrl && input.key_pressed(egui::Key::O) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_in_active_tab(folder, ctx.clone());
            }
            return;
        }
        if input.modifiers.ctrl && input.key_pressed(egui::Key::T) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_tab(folder, true, ctx.clone());
            }
            return;
        }
        if input.modifiers.ctrl && input.key_pressed(egui::Key::W) {
            self.close_tab(self.active_tab_idx);
            return;
        }
        if input.modifiers.ctrl && input.key_pressed(egui::Key::E) {
            if let Some(sel) = self.tab().selected_entry().cloned() {
                self.launch_rawsuite_develop(&sel.path);
            }
            return;
        }
        if input.modifiers.ctrl && input.key_pressed(egui::Key::Comma) {
            self.show_preferences_modal = !self.show_preferences_modal;
            return;
        }
        if input.modifiers.ctrl && input.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
            let next = if input.modifiers.shift {
                (self.active_tab_idx + self.tabs.len() - 1) % self.tabs.len()
            } else {
                (self.active_tab_idx + 1) % self.tabs.len()
            };
            self.activate_tab(next);
            return;
        }

        if input.key_pressed(egui::Key::F5) {
            if let Some(folder) = self.tab().folder.clone() {
                self.open_folder_in_active_tab(folder, ctx.clone());
            }
            return;
        }
        if input.key_pressed(egui::Key::F1)
            || (input.key_pressed(egui::Key::Slash) && input.modifiers.shift)
        {
            self.show_help_modal = !self.show_help_modal;
        }
        if input.key_pressed(egui::Key::F11) {
            self.set_fullscreen(ctx, !self.is_fullscreen);
        }
        if input.key_pressed(egui::Key::Escape) {
            self.show_help_modal = false;
            self.show_preferences_modal = false;
            if self.is_fullscreen {
                self.set_fullscreen(ctx, false);
            } else if !self.fit_mode {
                self.reset_viewport_zoom();
            }
        }

        if input.key_pressed(egui::Key::ArrowRight) || input.key_pressed(egui::Key::Space) {
            self.step_selection(1);
        } else if input.key_pressed(egui::Key::ArrowLeft) {
            self.step_selection(-1);
        } else if input.key_pressed(egui::Key::Home) {
            self.select_pos(0, false);
        } else if input.key_pressed(egui::Key::End) && !self.tab().visible_indices.is_empty() {
            let last = self.tab().visible_indices.len() - 1;
            self.select_pos(last, false);
        } else if input.key_pressed(egui::Key::PageDown) {
            self.step_selection(10);
        } else if input.key_pressed(egui::Key::PageUp) {
            self.step_selection(-10);
        }

        if input.key_pressed(egui::Key::P) {
            if input.modifiers.shift {
                if self.tab().selected_entry().is_some_and(|e| e.flag == CullFlag::Picked) {
                    self.set_current_flag(CullFlag::Unmarked);
                }
            } else {
                self.set_current_flag(CullFlag::Picked);
            }
        } else if input.key_pressed(egui::Key::X) {
            if input.modifiers.shift {
                if self.tab().selected_entry().is_some_and(|e| e.flag == CullFlag::Rejected) {
                    self.set_current_flag(CullFlag::Unmarked);
                }
            } else {
                self.set_current_flag(CullFlag::Rejected);
            }
        } else if input.key_pressed(egui::Key::U) {
            self.set_current_flag(CullFlag::Unmarked);
        }

        if input.key_pressed(egui::Key::Num0) {
            self.set_current_rating(0);
        } else if input.key_pressed(egui::Key::Num1) {
            self.set_current_rating(1);
        } else if input.key_pressed(egui::Key::Num2) {
            self.set_current_rating(2);
        } else if input.key_pressed(egui::Key::Num3) {
            self.set_current_rating(3);
        } else if input.key_pressed(egui::Key::Num4) {
            self.set_current_rating(4);
        } else if input.key_pressed(egui::Key::Num5) {
            self.set_current_rating(5);
        }

        if input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace) {
            if input.modifiers.ctrl && input.modifiers.shift {
                self.request_trash_modal(TrashBatchKind::PickedFlagged);
            } else if input.modifiers.ctrl && input.modifiers.alt {
                self.request_trash_modal(TrashBatchKind::Unmarked);
            } else if input.modifiers.ctrl {
                self.request_trash_modal(TrashBatchKind::Rejected);
            } else {
                self.request_trash_modal(TrashBatchKind::CurrentOnly);
            }
        }

        if input.key_pressed(egui::Key::G) {
            self.view_mode = if self.view_mode == ViewMode::Grid {
                ViewMode::Loupe
            } else {
                ViewMode::Grid
            };
        } else if input.key_pressed(egui::Key::E) {
            self.view_mode = ViewMode::Loupe;
        } else if input.key_pressed(egui::Key::C) {
            if input.modifiers.shift {
                if let Some(sel) = self.tab().selected_entry().cloned() {
                    self.pin_compare_image(sel.path, sel.exif.focus_point);
                    self.set_toast(format!("Pinned {} for Compare", sel.file_name), false);
                }
            } else {
                if self.pinned_compare_path.is_none() {
                    if let Some(sel) = self.tab().selected_entry().cloned() {
                        self.pin_compare_image(sel.path, sel.exif.focus_point);
                    }
                }
                self.view_mode = if self.view_mode == ViewMode::Compare {
                    ViewMode::Loupe
                } else {
                    ViewMode::Compare
                };
            }
        } else if input.key_pressed(egui::Key::Z) {
            self.toggle_100_percent_zoom(viewport_size);
        } else if input.key_pressed(egui::Key::F) {
            self.reset_viewport_zoom();
            self.trigger_current_decode();
        } else if input.key_pressed(egui::Key::R) {
            self.full_raw_demosaic = !self.full_raw_demosaic;
            self.trigger_current_decode();
        } else if input.key_pressed(egui::Key::K) {
            self.inspection.focus_peaking = !self.inspection.focus_peaking;
        } else if input.key_pressed(egui::Key::J) {
            self.inspection.show_clipping = !self.inspection.show_clipping;
        } else if input.key_pressed(egui::Key::I) {
            self.show_inspector = !self.show_inspector;
        } else if input.key_pressed(egui::Key::B) {
            self.show_filmstrip = !self.show_filmstrip;
        } else if input.key_pressed(egui::Key::A) {
            self.auto_advance = !self.auto_advance;
        }
    }

    fn render_splash_overlay(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let elapsed = self.splash_started_at.elapsed();
        ctx.request_repaint_after(Duration::from_millis(16));

        let progress = (elapsed.as_secs_f32() / SPLASH_MIN_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let scanning = self.tab().is_scanning;
        let stage = if progress < 0.35 {
            "Initializing wgpu hardware acceleration..."
        } else if progress < 0.7 {
            "Warming multicore RAW & SIMD image worker pools..."
        } else if scanning {
            "Scanning folder & indexing files..."
        } else {
            "Ready — launching culling workspace"
        };

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_rgb(10, 13, 20)))
            .show(ui, |ui| {
                let avail = ui.available_rect_before_wrap();
                let center = avail.center();

                ui.painter().circle_filled(
                    center - Vec2::new(0.0, 46.0),
                    150.0,
                    Color32::from_rgba_unmultiplied(56, 189, 248, 18),
                );

                let card_rect = Rect::from_center_size(center, Vec2::new(470.0, 350.0));
                ui.painter().rect_filled(
                    card_rect,
                    CornerRadius::same(18),
                    Color32::from_rgb(16, 21, 32),
                );
                ui.painter().rect_stroke(
                    card_rect,
                    CornerRadius::same(18),
                    Stroke::new(1.2, Color32::from_rgb(45, 58, 82)),
                    egui::StrokeKind::Inside,
                );

                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect.shrink(26.0)), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(4.0);
                        if let Some(tex) = &self.splash_logo {
                            ui.image((tex.id(), Vec2::splat(104.0)));
                        }
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("RawSuite: Pick")
                                .size(30.0)
                                .strong()
                                .color(Color32::from_rgb(241, 245, 249)),
                        );
                        ui.label(
                            RichText::new("High-Performance GPU RAW & Photo Culling")
                                .size(13.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(format!(
                                "GPU: {}   ·   Workers: {} threads",
                                self.gpu_summary,
                                self.pipeline.worker_count()
                            ))
                            .size(11.5)
                            .color(Color32::from_rgb(56, 189, 248)),
                        );
                        ui.add_space(18.0);
                        let bar = egui::ProgressBar::new(if scanning {
                            progress.min(0.88)
                        } else {
                            progress
                        })
                        .desired_width(360.0)
                        .fill(Color32::from_rgb(14, 165, 233));
                        ui.add(bar);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(stage)
                                .size(12.0)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Click or press Space to continue immediately")
                                .size(11.0)
                                .color(Color32::from_rgb(100, 116, 139)),
                        );
                    });
                });
            });
    }

    fn render_tab_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut activate_req = None;
        let mut close_req = None;
        let mut add_tab_req = false;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (idx, tab) in self.tabs.iter().enumerate() {
                let is_active = idx == self.active_tab_idx;
                let count_label = if tab.is_scanning {
                    "...".to_string()
                } else {
                    format!("{}", tab.all_entries.len())
                };
                let label = format!("📁 {} ({count_label})", tab.title);
                let fill = if is_active {
                    Color32::from_rgb(27, 39, 58)
                } else {
                    Color32::from_rgb(18, 24, 36)
                };
                let stroke_col = if is_active {
                    Color32::from_rgb(56, 189, 248)
                } else {
                    Color32::from_rgb(42, 54, 74)
                };

                egui::Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(1.0, stroke_col))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tab_resp = ui.selectable_label(
                                is_active,
                                RichText::new(label).size(12.0).color(if is_active {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(148, 163, 184)
                                }),
                            );
                            if tab_resp.clicked() {
                                activate_req = Some(idx);
                            }
                            if tab_resp.middle_clicked() && self.tabs.len() > 1 {
                                close_req = Some(idx);
                            }
                            if self.tabs.len() > 1
                                && ui
                                    .small_button("×")
                                    .on_hover_text("Close tab (Ctrl+W)")
                                    .clicked()
                            {
                                close_req = Some(idx);
                            }
                        });
                    });
            }

            if ui
                .small_button("+ Tab")
                .on_hover_text("Open folder in new tab (Ctrl+T)")
                .clicked()
            {
                add_tab_req = true;
            }
        });

        if let Some(idx) = activate_req {
            self.activate_tab(idx);
        }
        if let Some(idx) = close_req {
            self.close_tab(idx);
        }
        if add_tab_req {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_tab(folder, true, ctx.clone());
            }
        }
    }

    fn render_top_toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (picked, unmarked, rejected) = self.tab().counts();
        let total_count = self.tab().all_entries.len();

        let mut open_folder_clicked = false;
        let mut rescan_folder: Option<PathBuf> = None;
        let mut filter_changed = false;
        let mut sort_changed = false;
        let mut raw_toggled = false;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            if let Some(logo) = &self.splash_logo {
                ui.image((logo.id(), Vec2::splat(20.0)));
            }
            ui.label(
                RichText::new("RawSuite: Pick")
                    .strong()
                    .size(14.5)
                    .color(Color32::from_rgb(241, 245, 249)),
            );

            ui.separator();

            if ui
                .button(RichText::new("📂").strong())
                .on_hover_text("Open folder in active tab (Ctrl+O)")
                .clicked()
            {
                open_folder_clicked = true;
            }

            {
                let tab = self.tab_mut();
                if ui
                    .checkbox(&mut tab.recursive_scan, "Sub")
                    .on_hover_text("Include subfolders on folder scan")
                    .changed()
                {
                    rescan_folder = tab.folder.clone();
                }
            }

            ui.separator();

            ui.selectable_value(&mut self.view_mode, ViewMode::Loupe, "▢")
                .on_hover_text("Loupe view [E]");
            ui.selectable_value(&mut self.view_mode, ViewMode::Grid, "⊞")
                .on_hover_text("Grid view [G]");
            if ui
                .selectable_value(&mut self.view_mode, ViewMode::Compare, "◫")
                .on_hover_text("2-Up Compare view [C]")
                .clicked()
                && self.pinned_compare_path.is_none()
            {
                if let Some(sel) = self.tab().selected_entry().cloned() {
                    self.pin_compare_image(sel.path, sel.exif.focus_point);
                }
            }

            ui.separator();

            {
                let tab = self.tab_mut();
                let prev_filter = tab.filter_mode;
                ui.selectable_value(
                    &mut tab.filter_mode,
                    FilterMode::All,
                    format!("All ({total_count})"),
                )
                .on_hover_text("Show all images");
                ui.selectable_value(
                    &mut tab.filter_mode,
                    FilterMode::Picked,
                    RichText::new(format!("✓ {picked}"))
                        .color(Color32::from_rgb(52, 211, 153)),
                )
                .on_hover_text(format!("Picked ({picked})"));
                ui.selectable_value(
                    &mut tab.filter_mode,
                    FilterMode::Unmarked,
                    format!("○ {unmarked}"),
                )
                .on_hover_text(format!("Unmarked ({unmarked})"));
                ui.selectable_value(
                    &mut tab.filter_mode,
                    FilterMode::Rejected,
                    RichText::new(format!("✕ {rejected}"))
                        .color(Color32::from_rgb(248, 113, 113)),
                )
                .on_hover_text(format!("Rejected ({rejected})"));

                egui::ComboBox::from_id_salt("star_filter_combo")
                    .width(68.0)
                    .selected_text(match tab.filter_mode {
                        FilterMode::MinStars(n) => format!("{n}+ *"),
                        _ => "Stars".to_string(),
                    })
                    .show_ui(ui, |ui| {
                        for s in 1..=5 {
                            ui.selectable_value(
                                &mut tab.filter_mode,
                                FilterMode::MinStars(s),
                                format!("{s}+ Stars"),
                            );
                        }
                    });
                filter_changed = tab.filter_mode != prev_filter;
            }

            ui.separator();

            {
                let tab = self.tab_mut();
                let prev_sort = tab.sort_mode;
                egui::ComboBox::from_id_salt("sort_combo")
                    .width(96.0)
                    .selected_text(tab.sort_mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [
                            SortMode::FileName,
                            SortMode::CaptureTime,
                            SortMode::FileSizeDesc,
                            SortMode::RatingDesc,
                            SortMode::FlagStatus,
                        ] {
                            ui.selectable_value(&mut tab.sort_mode, mode, mode.label());
                        }
                    });
                sort_changed = tab.sort_mode != prev_sort;

                ui.add(
                    egui::TextEdit::singleline(&mut tab.search_query)
                        .hint_text("Search...")
                        .desired_width(88.0),
                );
            }

            ui.separator();

            if ui
                .toggle_value(&mut self.full_raw_demosaic, "RAW")
                .on_hover_text("Full 16-bit RAW sensor demosaicing [R]")
                .changed()
            {
                raw_toggled = true;
            }
            ui.toggle_value(&mut self.inspection.focus_peaking, "Peak")
                .on_hover_text("GPU Sobel Focus Peaking overlay [K]");
            ui.toggle_value(&mut self.show_focus_point, "AF")
                .on_hover_text("Show camera AF focus point box overlay");
            ui.toggle_value(&mut self.subject_tracking_zoom, "Track")
                .on_hover_text("Center 1:1 zoom (double-click/Z) & navigation on AF subject focus point");
            ui.toggle_value(&mut self.inspection.show_clipping, "Clip")
                .on_hover_text("Highlight & Shadow clipping overlay [J]");
            ui.toggle_value(&mut self.show_folder_tree, "Tree")
                .on_hover_text("Toggle left folder hierarchy panel");
            ui.toggle_value(&mut self.show_filmstrip, "Strip")
                .on_hover_text("Toggle bottom filmstrip [B]");
            ui.toggle_value(&mut self.show_inspector, "Info")
                .on_hover_text("Toggle right inspector panel [I]");
            if ui
                .selectable_label(self.is_fullscreen, "Full")
                .on_hover_text("Toggle Fullscreen [F11]")
                .clicked()
            {
                self.set_fullscreen(ctx, !self.is_fullscreen);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(self.show_about_modal, "ℹ About")
                    .on_hover_text("About RawSuite: Pick")
                    .clicked()
                {
                    self.show_about_modal = !self.show_about_modal;
                }
                if ui
                    .selectable_label(self.show_help_modal, "? Help")
                    .on_hover_text("Keyboard shortcuts (F1)")
                    .clicked()
                {
                    self.show_help_modal = !self.show_help_modal;
                }
                if ui
                    .selectable_label(self.show_preferences_modal, "⚙ Settings")
                    .on_hover_text("Settings (Ctrl+,)")
                    .clicked()
                {
                    self.show_preferences_modal = !self.show_preferences_modal;
                }
            });
        });

        if open_folder_clicked {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_in_active_tab(folder, ctx.clone());
            }
            return;
        }
        if let Some(folder) = rescan_folder {
            self.open_folder_in_active_tab(folder, ctx.clone());
            return;
        }
        if sort_changed {
            let mode = self.tab().sort_mode;
            sort_entries(&mut self.tab_mut().all_entries, mode);
            self.tab_mut().rebuild_visible_list(None);
            self.trigger_current_decode();
        } else if filter_changed {
            self.tab_mut().rebuild_visible_list(None);
            self.trigger_current_decode();
        } else if raw_toggled {
            self.trigger_current_decode();
        }
    }

    fn render_right_inspector(&mut self, ui: &mut egui::Ui) {
        let (picked, unmarked, rejected) = self.tab().counts();
        let mem = self.memory_stats();
        let selected_entry = self.tab().selected_entry().cloned();
        let trash_history = self.tab().trash_history.clone();

        let mut req_trash: Option<TrashBatchKind> = None;
        let mut copy_dest: Option<PathBuf> = None;

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading(RichText::new("Inspector").size(15.0));
            ui.add_space(6.0);

            ui.label(RichText::new("Histogram & Focus").strong().size(12.5));
            if let Some(frame) = &self.current_frame {
                if let Some(stats) = &frame.stats {
                    draw_histogram(ui, stats);
                    ui.add_space(6.0);

                    let sharp = stats.sharpness_score;
                    let sharp_color = if sharp >= 35.0 {
                        Color32::from_rgb(52, 211, 153)
                    } else if sharp >= 18.0 {
                        Color32::from_rgb(251, 191, 36)
                    } else {
                        Color32::from_rgb(248, 113, 113)
                    };
                    ui.horizontal(|ui| {
                        ui.label("Sharpness:");
                        ui.label(
                            RichText::new(format!("{sharp:.1} / 100"))
                                .strong()
                                .color(sharp_color),
                        );
                    });
                    ui.add(
                        egui::ProgressBar::new((sharp / 100.0).clamp(0.0, 1.0))
                            .fill(sharp_color)
                            .desired_height(6.0),
                    );
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Hi Clip: {:.1}%", stats.highlight_clip_pct))
                                .size(11.5)
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                        ui.label(" · ");
                        ui.label(
                            RichText::new(format!("Lo Clip: {:.1}%", stats.shadow_clip_pct))
                                .size(11.5)
                                .color(Color32::from_rgb(96, 165, 250)),
                        );
                    });
                } else {
                    ui.label(
                        RichText::new("Computing full-frame metrics...")
                            .size(11.5)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                }
            } else {
                ui.label(
                    RichText::new("No active frame")
                        .size(11.5)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
            }

            ui.separator();

            egui::CollapsingHeader::new(RichText::new("GPU Quick Inspect").strong().size(12.5))
                .default_open(true)
                .show(ui, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.inspection.exposure_ev, -2.5..=2.5)
                            .text("EV")
                            .step_by(0.1),
                    );
                    ui.horizontal(|ui| {
                        if ui.small_button("Reset EV").clicked() {
                            self.inspection.exposure_ev = 0.0;
                        }
                        ui.checkbox(&mut self.inspection.checkerboard_alpha, "Alpha Grid");
                    });
                });

            ui.separator();

            egui::CollapsingHeader::new(RichText::new("File & EXIF").strong().size(12.5))
                .default_open(true)
                .show(ui, |ui| {
                    if let Some(entry) = &selected_entry {
                        egui::Grid::new("exif_meta_grid")
                            .num_columns(2)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                kv_row(ui, "File", &entry.file_name);
                                kv_row(
                                    ui,
                                    "Type",
                                    if entry.is_raw { "RAW Camera" } else { "Standard Image" },
                                );
                                kv_row(
                                    ui,
                                    "Size",
                                    &format!("{:.2} MB", entry.file_size as f64 / (1024.0 * 1024.0)),
                                );
                                if let Some(frame) = &self.current_frame {
                                    if frame.path == entry.path {
                                        kv_row(
                                            ui,
                                            "Dims",
                                            &format!("{} × {} px", frame.source_width, frame.source_height),
                                        );
                                        kv_row(
                                            ui,
                                            "Pipeline",
                                            &format!("{} ({:.0} ms)", frame.source_kind, frame.decode_ms),
                                        );
                                    }
                                }
                                if let Some(cam) = &entry.exif.camera_model {
                                    kv_row(ui, "Camera", cam);
                                }
                                if let Some(lens) = &entry.exif.lens_model {
                                    kv_row(ui, "Lens", lens);
                                }
                                if let Some(fl) = entry.exif.focal_length_mm {
                                    kv_row(ui, "Focal", &format!("{fl:.0} mm"));
                                }
                                if let Some(fnum) = entry.exif.aperture_f {
                                    kv_row(ui, "Aperture", &format!("f/{fnum:.1}"));
                                }
                                if let Some(shutter) = &entry.exif.shutter_speed {
                                    kv_row(ui, "Shutter", shutter);
                                }
                                if let Some(iso) = entry.exif.iso {
                                    kv_row(ui, "ISO", &format!("{iso}"));
                                }
                                if let Some(dt) = &entry.exif.capture_time {
                                    kv_row(ui, "Captured", dt);
                                }
                            });
                    } else {
                        ui.label(
                            RichText::new("No file selected")
                                .size(11.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                    }
                });

            ui.separator();

            egui::CollapsingHeader::new(RichText::new("Cull & Safe Trash Actions").strong().size(12.5))
                .default_open(true)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Files are ALWAYS moved to Recycle Bin — never permanently deleted.")
                            .size(11.0)
                            .color(Color32::from_rgb(52, 211, 153)),
                    );
                    ui.add_space(4.0);

                    if ui
                        .add_enabled(
                            rejected > 0,
                            egui::Button::new(format!("🗑 Move Rejected to Trash ({rejected})"))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Rejected);
                    }

                    if ui
                        .add_enabled(
                            picked > 0,
                            egui::Button::new(format!("🗑 Move Flagged to Trash ({picked})"))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::PickedFlagged);
                    }

                    if ui
                        .add_enabled(
                            unmarked > 0,
                            egui::Button::new(format!("🗑 Move Unmarked to Trash ({unmarked})"))
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Unmarked);
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(picked > 0, egui::Button::new("📤 Copy Picks..."))
                            .on_hover_text("Copy all Picked/Flagged photos to a destination folder")
                            .clicked()
                        {
                            copy_dest = rfd::FileDialog::new().pick_folder();
                        }
                        if ui
                            .button("🏷 Export XMP")
                            .on_hover_text("Write Lightroom-compatible .xmp sidecars for flagged/rated photos")
                            .clicked()
                        {
                            match export_xmp_sidecars(&self.tab().all_entries) {
                                Ok(n) => self.set_toast(format!("Exported {n} XMP sidecar file(s)."), false),
                                Err(e) => self.set_toast(e, true),
                            }
                        }
                    });
                });

            ui.separator();
            egui::CollapsingHeader::new(RichText::new("External Editor").strong().size(12.5))
                .default_open(true)
                .show(ui, |ui| {
                    let selected_path_for_edit = self.tab().selected_entry().map(|e| e.path.clone());
                    if ui
                        .add_enabled(
                            selected_path_for_edit.is_some(),
                            egui::Button::new("🎨 Edit in RawSuite: Develop")
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .on_hover_text("Open selected photo in RawSuite: Develop [Ctrl+E]")
                        .clicked()
                    {
                        if let Some(p) = &selected_path_for_edit {
                            self.launch_rawsuite_develop(p);
                        }
                    }
                    ui.add_space(4.0);
                    if ui
                        .add_enabled(
                            selected_path_for_edit.is_some(),
                            egui::Button::new("📷 Edit in Lightroom")
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .on_hover_text("Open selected photo in Adobe Lightroom")
                        .clicked()
                    {
                        if let Some(p) = &selected_path_for_edit {
                            self.launch_lightroom(p);
                        }
                    }
                });

            ui.separator();
            let dup_count = self.tab().duplicate_paths.len();
            let has_entries = !self.tab().all_entries.is_empty();
            let tool_busy = self.active_tool_job.is_some();
            let mut req_rename = false;
            let mut req_find_dups = false;
            egui::CollapsingHeader::new(RichText::new("Batch Tools").strong().size(12.5))
                .default_open(false)
                .show(ui, |ui| {
                    if let Some(job) = &self.active_tool_job {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(
                                RichText::new(job.label)
                                    .size(11.5)
                                    .color(Color32::from_rgb(56, 189, 248)),
                            );
                        });
                        ui.add_space(4.0);
                    }
                    if ui
                        .add_enabled(
                            has_entries && !tool_busy,
                            egui::Button::new("📅 Rename by Date Taken")
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .on_hover_text(
                            "Prefix files (0001_, 0002_...) in EXIF Date Taken order while retaining original names",
                        )
                        .clicked()
                    {
                        req_rename = true;
                    }
                    ui.add_space(3.0);
                    if ui
                        .add_enabled(
                            has_entries && !tool_busy,
                            egui::Button::new("🧬 Find Exact Duplicates")
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .on_hover_text(
                            "Detect byte-identical duplicates (keeps 1 original per group and marks extras as Rejected)",
                        )
                        .clicked()
                    {
                        req_find_dups = true;
                    }
                    ui.add_space(3.0);
                    if ui
                        .add_enabled(
                            dup_count > 0 && !tool_busy,
                            egui::Button::new(format!("🗑 Move Duplicates to Trash ({dup_count})"))
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .on_hover_text("Move marked exact duplicates to Windows Recycle Bin")
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Duplicates);
                    }
                });
            if req_rename {
                self.start_rename_by_date_job(&ui.ctx().clone());
            }
            if req_find_dups {
                self.start_find_duplicates_job(&ui.ctx().clone());
            }

            if !trash_history.is_empty() {
                ui.separator();
                ui.label(RichText::new("Recent Recycle Bin Log").strong().size(12.0));
                for item in trash_history.iter().take(5) {
                    ui.label(
                        RichText::new(format!(
                            "• {} ({} moved): {}",
                            item.reason,
                            item.moved_count,
                            item.sample_names.join(", ")
                        ))
                        .size(11.0)
                        .color(Color32::from_rgb(148, 163, 184)),
                    );
                }
            }

            ui.separator();
            ui.label(RichText::new("Memory / GPU & Load Stats").strong().size(12.0));

            let total_vis = self.tab().visible_indices.len();
            let thumbs_done = self.thumbs_loaded_for_tab.len().min(total_vis);
            let thumb_frac = if total_vis > 0 {
                thumbs_done as f32 / total_vis as f32
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(thumb_frac)
                    .desired_height(14.0)
                    .text(format!(
                        "Thumbs {thumbs_done}/{total_vis} · {:.1} ms (avg {:.1} ms)",
                        self.last_thumb_load_ms, self.avg_thumb_load_ms
                    )),
            );

            let (main_frac, main_txt) = if self.main_is_loading {
                let elapsed = self.main_load_started_at.elapsed().as_secs_f32() * 1000.0;
                let pulse = (0.25 + (elapsed / 600.0).fract() * 0.65).clamp(0.15, 0.95);
                (pulse, format!("Decoding image... {:.0} ms", elapsed))
            } else if let Some(frame) = &self.current_frame {
                (
                    1.0,
                    format!("Image: {:.1} ms ({})", self.last_main_load_ms, frame.tier.label()),
                )
            } else {
                (0.0, "Image: idle".to_string())
            };
            ui.add(
                egui::ProgressBar::new(main_frac)
                    .desired_height(14.0)
                    .animate(self.main_is_loading)
                    .text(main_txt),
            );

            ui.label(
                RichText::new(format!(
                    "RAM: {:.0}/{:.0} MB main · {:.0}/{:.0} MB thumb | VRAM: {:.0}/{:.0} MB · {}/{} UI tex",
                    mem.main_ram_bytes as f64 / (1024.0 * 1024.0),
                    mem.main_ram_cap_bytes as f64 / (1024.0 * 1024.0),
                    mem.thumb_ram_bytes as f64 / (1024.0 * 1024.0),
                    mem.thumb_ram_cap_bytes as f64 / (1024.0 * 1024.0),
                    mem.vram_main_bytes as f64 / (1024.0 * 1024.0),
                    mem.vram_main_cap_bytes as f64 / (1024.0 * 1024.0),
                    mem.ui_thumb_tex_count,
                    mem.ui_thumb_tex_cap,
                ))
                .size(10.5)
                .color(Color32::from_rgb(148, 163, 184)),
            );
            ui.label(
                RichText::new(&self.gpu_summary)
                    .size(10.5)
                    .color(Color32::from_rgb(100, 116, 139)),
            );
        });

        if let Some(kind) = req_trash {
            self.request_trash_modal(kind);
        }
        if let Some(dest) = copy_dest {
            self.copy_picked_to_folder(&dest);
        }
    }

    fn copy_picked_to_folder(&mut self, dest: &Path) {
        let picks: Vec<PathBuf> = self
            .tab()
            .all_entries
            .iter()
            .filter(|e| e.flag == CullFlag::Picked)
            .map(|e| e.path.clone())
            .collect();
        let mut copied = 0usize;
        for src in picks {
            if let Some(name) = src.file_name() {
                let target = dest.join(name);
                if std::fs::copy(&src, &target).is_ok() {
                    copied += 1;
                }
            }
        }
        self.set_toast(
            format!("Copied {copied} picked file(s) to {}", dest.display()),
            false,
        );
    }

    fn render_action_dock(&mut self, ui: &mut egui::Ui, viewport_size: Vec2) {
        let (picked_count, _, rejected_count) = self.tab().counts();
        let selected = self.tab().selected_entry();
        let current_flag = selected.map(|e| e.flag).unwrap_or(CullFlag::Unmarked);
        let current_rating = selected.map(|e| e.rating).unwrap_or(0);
        let has_selection = selected.is_some();
        let selected_pos = self.tab().selected_visible_pos;
        let visible_len = self.tab().visible_indices.len();

        egui::ScrollArea::horizontal()
            .id_salt("action_dock_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);

                    if ui
                        .add_enabled(
                            selected_pos > 0,
                            egui::Button::new(RichText::new("◀").size(18.0).strong())
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(52.0, 48.0)),
                        )
                        .on_hover_text("Previous image [←]")
                        .clicked()
                    {
                        self.step_selection(-1);
                    }

                    let pick_selected = current_flag == CullFlag::Picked;
                    let pick_btn = egui::Button::new(
                        RichText::new("✓")
                            .size(20.0)
                            .strong()
                            .color(if pick_selected {
                                Color32::from_rgb(6, 24, 16)
                            } else {
                                Color32::from_rgb(167, 243, 208)
                            }),
                    )
                    .fill(if pick_selected {
                        Color32::from_rgb(16, 185, 129)
                    } else {
                        Color32::from_rgb(18, 52, 39)
                    })
                    .stroke(Stroke::new(
                        if pick_selected { 2.0 } else { 1.0 },
                        Color32::from_rgb(16, 185, 129),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(62.0, 48.0));
                    if ui
                        .add_enabled(has_selection, pick_btn)
                        .on_hover_text("Flag / Pick [P]")
                        .clicked()
                    {
                        self.set_current_flag(CullFlag::Picked);
                    }

                    let unmark_selected = current_flag == CullFlag::Unmarked;
                    let unmark_btn = egui::Button::new(
                        RichText::new("○")
                            .size(19.0)
                            .strong()
                            .color(Color32::from_rgb(226, 232, 240)),
                    )
                    .fill(if unmark_selected {
                        Color32::from_rgb(71, 85, 105)
                    } else {
                        Color32::from_rgb(30, 41, 59)
                    })
                    .stroke(Stroke::new(1.0, Color32::from_rgb(100, 116, 139)))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(52.0, 48.0));
                    if ui
                        .add_enabled(has_selection, unmark_btn)
                        .on_hover_text("Unmark [U]")
                        .clicked()
                    {
                        self.set_current_flag(CullFlag::Unmarked);
                    }

                    let rej_selected = current_flag == CullFlag::Rejected;
                    let rej_btn = egui::Button::new(
                        RichText::new("✕")
                            .size(20.0)
                            .strong()
                            .color(if rej_selected {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(254, 202, 202)
                            }),
                    )
                    .fill(if rej_selected {
                        Color32::from_rgb(220, 38, 38)
                    } else {
                        Color32::from_rgb(68, 22, 26)
                    })
                    .stroke(Stroke::new(
                        if rej_selected { 2.0 } else { 1.0 },
                        Color32::from_rgb(239, 68, 68),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(62.0, 48.0));
                    if ui
                        .add_enabled(has_selection, rej_btn)
                        .on_hover_text("Reject [X]")
                        .clicked()
                    {
                        self.set_current_flag(CullFlag::Rejected);
                    }

                    ui.separator();

                    ui.allocate_ui_with_layout(
                        Vec2::new(244.0, 48.0),
                        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                        |ui| {
                            egui::Frame::new()
                                .fill(Color32::from_rgb(20, 26, 38))
                                .stroke(Stroke::new(1.0, Color32::from_rgb(45, 58, 82)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            for star in 1..=5u8 {
                                                let lit = star <= current_rating;
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    Vec2::new(36.0, 38.0),
                                                    if has_selection {
                                                        Sense::click()
                                                    } else {
                                                        Sense::hover()
                                                    },
                                                );
                                                let hovered = has_selection && resp.hovered();
                                                let fill = if lit {
                                                    Some(Color32::from_rgb(251, 191, 36))
                                                } else if hovered {
                                                    Some(Color32::from_rgba_unmultiplied(
                                                        251, 191, 36, 90,
                                                    ))
                                                } else {
                                                    None
                                                };
                                                let stroke_col = if lit || hovered {
                                                    Color32::from_rgb(251, 191, 36)
                                                } else {
                                                    Color32::from_rgb(100, 116, 139)
                                                };
                                                paint_star(
                                                    ui.painter(),
                                                    rect.center(),
                                                    12.0,
                                                    fill,
                                                    Stroke::new(1.5, stroke_col),
                                                );
                                                if resp
                                                    .on_hover_text(format!(
                                                        "Set {star} star(s) [key {star}]"
                                                    ))
                                                    .clicked()
                                                    && has_selection
                                                {
                                                    let next_rating = if current_rating == star {
                                                        0
                                                    } else {
                                                        star
                                                    };
                                                    self.set_current_rating(next_rating);
                                                }
                                            }
                                            if ui
                                                .add_enabled(
                                                    has_selection && current_rating > 0,
                                                    egui::Button::new(
                                                        RichText::new("0").size(14.0).strong(),
                                                    )
                                                    .corner_radius(CornerRadius::same(8))
                                                    .min_size(Vec2::new(34.0, 38.0)),
                                                )
                                                .on_hover_text("Clear star rating [0]")
                                                .clicked()
                                            {
                                                self.set_current_rating(0);
                                            }
                                        },
                                    );
                                });
                        },
                    );

                    ui.separator();

                    let trash_cur_btn = egui::Button::new(
                        RichText::new("🗑")
                            .size(18.0)
                            .strong()
                            .color(Color32::from_rgb(254, 215, 170)),
                    )
                    .fill(Color32::from_rgb(74, 37, 20))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(234, 88, 12)))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(52.0, 48.0));
                    if ui
                        .add_enabled(has_selection, trash_cur_btn)
                        .on_hover_text(
                            "Move current photo to OS Recycle Bin [Del] (never permanently deleted)",
                        )
                        .clicked()
                    {
                        self.request_trash_modal(TrashBatchKind::CurrentOnly);
                    }

                    let trash_rej_btn = egui::Button::new(
                        RichText::new(format!("🗑 ✕ {rejected_count}"))
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(153, 27, 27))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(248, 113, 113)))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(82.0, 48.0));
                    if ui
                        .add_enabled(rejected_count > 0, trash_rej_btn)
                        .on_hover_text("Move all Rejected photos to Windows Recycle Bin [Ctrl+Backspace]")
                        .clicked()
                    {
                        self.request_trash_modal(TrashBatchKind::Rejected);
                    }

                    let trash_flagged_btn = egui::Button::new(
                        RichText::new(format!("🗑 ✓ {picked_count}"))
                            .size(14.5)
                            .strong()
                            .color(Color32::from_rgb(254, 243, 199)),
                    )
                    .fill(Color32::from_rgb(92, 54, 16))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(245, 158, 11)))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(82.0, 48.0));
                    if ui
                        .add_enabled(picked_count > 0, trash_flagged_btn)
                        .on_hover_text(
                            "Move all Flagged photos to Windows Recycle Bin [Ctrl+Shift+Backspace]",
                        )
                        .clicked()
                    {
                        self.request_trash_modal(TrashBatchKind::PickedFlagged);
                    }

                    ui.separator();

                    ui.add_sized(
                        Vec2::new(50.0, 48.0),
                        egui::Label::new(
                            RichText::new(format!("{:.0}%", self.zoom * 100.0))
                                .monospace()
                                .size(13.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        ),
                    );
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Fit").size(13.5).strong())
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(48.0, 48.0)),
                        )
                        .on_hover_text("Fit to screen [F]")
                        .clicked()
                    {
                        self.reset_viewport_zoom();
                        self.trigger_current_decode();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("1:1").size(13.5).strong())
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(48.0, 48.0)),
                        )
                        .on_hover_text("Toggle 100% zoom [Z]")
                        .clicked()
                    {
                        self.toggle_100_percent_zoom(viewport_size);
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Auto").size(13.5).strong())
                                .selected(self.auto_advance)
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(56.0, 48.0)),
                        )
                        .on_hover_text("Auto-advance after flagging or rating [A]")
                        .clicked()
                    {
                        self.auto_advance = !self.auto_advance;
                    }

                    if ui
                        .add_enabled(
                            selected_pos + 1 < visible_len,
                            egui::Button::new(RichText::new("▶").size(18.0).strong())
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(52.0, 48.0)),
                        )
                        .on_hover_text("Next image [→ / Space]")
                        .clicked()
                    {
                        self.step_selection(1);
                    }
                });
            });
    }

    fn render_filmstrip(&mut self, ui: &mut egui::Ui) {
        let total = self.tab().visible_indices.len();
        if total == 0 {
            ui.centered_and_justified(|ui| {
                ui.label("No images match the current filter.");
            });
            return;
        }

        let card_h = filmstrip_card_height(ui.available_height());
        let card_w = (card_h * 1.16).clamp(84.0, 260.0);
        let spacing = 8.0f32;
        let step_w = card_w + spacing;
        if filmstrip_step_changed(self.last_filmstrip_step_w, step_w) {
            self.last_filmstrip_step_w = step_w;
            self.scroll_filmstrip_to_selected = true;
        }

        let mut clicked_pos = None;
        let mut double_clicked_path: Option<PathBuf> = None;
        let mut context_action: Option<ThumbContextAction> = None;
        let mut missing_enqueue: Vec<(usize, PathBuf, String)> = Vec::new();
        let selected_pos = self.tab().selected_visible_pos;

        let filmstrip_rect = ui.available_rect_before_wrap();
        let (wheel_delta, middle_drag_x) = if ui.rect_contains_pointer(filmstrip_rect) {
            ui.input(|i| {
                let mid = if i.pointer.button_down(egui::PointerButton::Middle) {
                    i.pointer.delta().x
                } else {
                    0.0
                };
                (i.smooth_scroll_delta, mid)
            })
        } else {
            (Vec2::ZERO, 0.0)
        };
        if middle_drag_x.abs() > 0.0 {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        ui.scope(|ui| {
            configure_always_visible_scrollbar(ui.style_mut());
            egui::ScrollArea::horizontal()
                .id_salt(("filmstrip_scroll", self.tab().id))
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show_viewport(ui, |ui, viewport| {
                let horiz_delta =
                    wheel_delta.y * 400.0 + wheel_delta.x * 40.0 + middle_drag_x * 2.0;
                if horiz_delta.abs() > 0.1 {
                    ui.scroll_with_delta(Vec2::new(horiz_delta, 0.0));
                }

                let total_w = total as f32 * step_w;
                let (strip_rect, _) =
                    ui.allocate_exact_size(Vec2::new(total_w, card_h + 4.0), Sense::hover());

                if self.scroll_filmstrip_to_selected {
                    let sel_rect = filmstrip_card_rect(
                        strip_rect.min,
                        selected_pos,
                        card_w,
                        card_h,
                        spacing,
                    );
                    ui.scroll_to_rect(sel_rect.expand(36.0), Some(egui::Align::Center));
                    self.scroll_filmstrip_to_selected = false;
                }

                let first_vis = ((viewport.min.x / step_w).floor() as isize - 3).max(0) as usize;
                let last_vis =
                    ((viewport.max.x / step_w).ceil() as usize + 4).min(total.saturating_sub(1));
                self.pipeline.update_visible_thumb_range(first_vis, last_vis);

                for vis_pos in first_vis..=last_vis {
                    let entry_idx = self.tabs[self.active_tab_idx].visible_indices[vis_pos];
                    let entry = &self.tabs[self.active_tab_idx].all_entries[entry_idx];
                    let card_rect =
                        filmstrip_card_rect(strip_rect.min, vis_pos, card_w, card_h, spacing);

                    let is_selected = vis_pos == selected_pos;
                    let resp = ui.interact(
                        card_rect,
                        egui::Id::unique(("film_card", self.tabs[self.active_tab_idx].id, entry.id)),
                        Sense::click(),
                    );
                    if resp.clicked() {
                        clicked_pos = Some(vis_pos);
                    }
                    if resp.double_clicked() {
                        clicked_pos = Some(vis_pos);
                        double_clicked_path = Some(entry.path.clone());
                    }
                    resp.context_menu(|ui| {
                        render_thumb_context_menu(ui, entry_idx, entry, &mut context_action);
                    });

                    let border_color = if is_selected {
                        Color32::from_rgb(56, 189, 248)
                    } else {
                        match entry.flag {
                            CullFlag::Picked => Color32::from_rgb(16, 185, 129),
                            CullFlag::Rejected => Color32::from_rgb(239, 68, 68),
                            CullFlag::Unmarked => Color32::from_rgb(40, 50, 68),
                        }
                    };

                    ui.painter().rect_filled(
                        card_rect,
                        CornerRadius::same(6),
                        if is_selected {
                            Color32::from_rgb(24, 36, 56)
                        } else {
                            Color32::from_rgb(16, 21, 32)
                        },
                    );

                    let thumb_area = Rect::from_min_max(
                        card_rect.min + Vec2::new(4.0, 4.0),
                        Pos2::new(card_rect.max.x - 4.0, card_rect.max.y - 22.0),
                    );
                    if let Some(tex) = self.thumb_textures.get(&entry.path) {
                        paint_fit_texture(ui.painter(), thumb_area, tex);
                    } else {
                        if let Some(cached_frame) = self.pipeline.get_cached_thumbnail(&entry.path) {
                            self.pending_thumb_frames
                                .entry(entry.path.clone())
                                .or_insert(cached_frame);
                        } else {
                            missing_enqueue.push((
                                vis_pos,
                                entry.path.clone(),
                                entry.fingerprint(),
                            ));
                        }
                        ui.painter().rect_filled(
                            thumb_area,
                            CornerRadius::same(4),
                            Color32::from_rgb(25, 32, 46),
                        );
                    }

                    if entry.flag != CullFlag::Unmarked {
                        let (badge_txt, badge_bg) = match entry.flag {
                            CullFlag::Picked => ("✓", Color32::from_rgb(16, 185, 129)),
                            CullFlag::Rejected => ("✕", Color32::from_rgb(239, 68, 68)),
                            CullFlag::Unmarked => ("", Color32::TRANSPARENT),
                        };
                        let badge_rect = Rect::from_min_size(
                            thumb_area.min + Vec2::splat(3.0),
                            Vec2::splat(16.0),
                        );
                        ui.painter()
                            .rect_filled(badge_rect, CornerRadius::same(4), badge_bg);
                        ui.painter().text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            badge_txt,
                            FontId::proportional(11.0),
                            Color32::WHITE,
                        );
                    }

                    if entry.is_raw {
                        let raw_rect = Rect::from_min_size(
                            Pos2::new(thumb_area.max.x - 32.0, thumb_area.min.y + 3.0),
                            Vec2::new(29.0, 14.0),
                        );
                        ui.painter().rect_filled(
                            raw_rect,
                            CornerRadius::same(3),
                            Color32::from_rgba_unmultiplied(14, 165, 233, 210),
                        );
                        ui.painter().text(
                            raw_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "RAW",
                            FontId::proportional(9.5),
                            Color32::WHITE,
                        );
                    }

                    if self.tabs[self.active_tab_idx]
                        .duplicate_paths
                        .contains(&entry.path)
                    {
                        let dup_rect = Rect::from_min_size(
                            Pos2::new(thumb_area.min.x + 3.0, thumb_area.min.y + 3.0),
                            Vec2::new(29.0, 14.0),
                        );
                        ui.painter().rect_filled(
                            dup_rect,
                            CornerRadius::same(3),
                            Color32::from_rgba_unmultiplied(220, 38, 38, 225),
                        );
                        ui.painter().text(
                            dup_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "DUP",
                            FontId::proportional(9.5),
                            Color32::WHITE,
                        );
                    }

                    ui.painter().text(
                        Pos2::new(card_rect.min.x + 5.0, card_rect.max.y - 11.0),
                        egui::Align2::LEFT_CENTER,
                        truncate_middle(&entry.file_name, 14),
                        FontId::proportional(10.5),
                        Color32::from_rgb(203, 213, 225),
                    );
                    if entry.rating > 0 {
                        let star_r = 4.0;
                        let step = 9.0;
                        let y = card_rect.max.y - 11.0;
                        for s in 0..entry.rating {
                            let x = card_rect.max.x - 8.0 - (entry.rating - 1 - s) as f32 * step;
                            paint_star(
                                ui.painter(),
                                Pos2::new(x, y),
                                star_r,
                                Some(Color32::from_rgb(251, 191, 36)),
                                Stroke::NONE,
                            );
                        }
                    }

                    ui.painter().rect_stroke(
                        card_rect,
                        CornerRadius::same(6),
                        Stroke::new(if is_selected { 2.5 } else { 1.0 }, border_color),
                        egui::StrokeKind::Inside,
                    );
                }
            });
        });

        if !missing_enqueue.is_empty() {
            self.pipeline
                .enqueue_thumbnails(self.thumb_epoch, &missing_enqueue);
        }
        if let Some(pos) = clicked_pos {
            self.select_pos(pos, false);
        }
        if let Some(path) = double_clicked_path {
            self.open_in_configured_double_click_app(&path);
        }
        if let Some(action) = context_action {
            self.apply_thumb_context_action(action);
        }
    }

    fn render_loupe_or_compare(&mut self, ui: &mut egui::Ui) -> Vec2 {
        let avail_rect = ui.available_rect_before_wrap();
        if self.tab().all_entries.is_empty() && !self.tab().is_scanning {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(avail_rect.height() * 0.25);
                    if let Some(logo) = &self.splash_logo {
                        ui.image((logo.id(), Vec2::splat(72.0)));
                    }
                    ui.add_space(10.0);
                    ui.heading("Open or Drag-and-Drop a Photo / RAW Folder to Begin Culling");
                    ui.label(
                        RichText::new("Supports Sony ARW, Canon CR2/CR3, Nikon NEF, Fuji RAF, DNG, JPEG, PNG, WebP, TIFF")
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                });
            });
            return avail_rect.size();
        }

        if self.view_mode == ViewMode::Compare {
            let pinned_path = self.pinned_compare_path.clone();
            let pinned_banner = pinned_path.as_ref().and_then(|p| {
                p.file_name()
                    .map(|n| format!("PINNED A · {}", n.to_string_lossy()))
            });
            let pinned_fp = self.pinned_compare_focus;
            let right_sel = self.tab().selected_entry();
            let right_title = right_sel.map(|e| format!("LIVE B · {}", e.file_name));
            let right_fp = right_sel.and_then(|e| e.exif.focus_point);

            ui.columns(2, |cols| {
                let left_rect = cols[0].available_rect_before_wrap();
                self.render_single_gpu_canvas(
                    &mut cols[0],
                    0,
                    left_rect,
                    self.compare_frame.clone(),
                    pinned_banner,
                    pinned_fp,
                );

                let right_rect = cols[1].available_rect_before_wrap();
                self.render_single_gpu_canvas(
                    &mut cols[1],
                    1,
                    right_rect,
                    self.current_frame.clone(),
                    right_title,
                    right_fp,
                );
            });
            return avail_rect.size();
        }

        let vis_len = self.tab().visible_indices.len().max(1);
        let sel_pos = self.tab().selected_visible_pos;
        let sel_entry = self.tab().selected_entry();
        let current_title = sel_entry.map(|e| {
            format!(
                "{} / {}  ·  {}  [{}]",
                sel_pos + 1,
                vis_len,
                e.file_name,
                e.flag.label()
            )
        });
        let current_fp = sel_entry.and_then(|e| e.exif.focus_point);
        self.render_single_gpu_canvas(
            ui,
            0,
            avail_rect,
            self.current_frame.clone(),
            current_title,
            current_fp,
        );
        avail_rect.size()
    }

    fn render_single_gpu_canvas(
        &mut self,
        ui: &mut egui::Ui,
        slot_id: usize,
        rect: Rect,
        frame_opt: Option<DecodedFrame>,
        banner: Option<String>,
        focus_point: Option<FocusPoint>,
    ) {
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        self.last_viewport_size = rect.size();

        if resp.hovered() {
            let (scroll_y, scroll_x) =
                ui.input(|i| (i.smooth_scroll_delta.y, i.smooth_scroll_delta.x));
            if scroll_y.abs() > 0.1 {
                let factor = (1.0 + scroll_y * 0.0025).clamp(0.75, 1.35);
                let old_zoom = self.zoom;
                let new_zoom = (old_zoom * factor).clamp(0.25, 16.0);
                if let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
                    let rel = (pointer - rect.center()) / rect.size().max(Vec2::splat(1.0));
                    let ratio = new_zoom / old_zoom;
                    self.pan_norm = (self.pan_norm - rel) * ratio + rel;
                }
                self.zoom = new_zoom;
                self.fit_mode = (self.zoom - 1.0).abs() < 0.02;
                if self.zoom >= 1.15 {
                    self.trigger_current_decode();
                }
            } else if self.fit_mode
                && scroll_x.abs() > 28.0
                && self.last_wheel_swipe_at.elapsed() > Duration::from_millis(220)
            {
                if scroll_x < 0.0 {
                    self.step_selection(1);
                } else {
                    self.step_selection(-1);
                }
                self.last_wheel_swipe_at = Instant::now();
            }
        }
        if resp.drag_started() {
            self.swipe_accum_x = 0.0;
            self.swipe_triggered = false;
        }
        if resp.dragged() {
            if self.fit_mode {
                self.swipe_accum_x += resp.drag_delta().x;
                if !self.swipe_triggered && self.swipe_accum_x.abs() >= 60.0 {
                    if self.swipe_accum_x < 0.0 {
                        self.step_selection(1);
                    } else {
                        self.step_selection(-1);
                    }
                    self.swipe_triggered = true;
                }
            } else {
                let delta = resp.drag_delta() / rect.size().max(Vec2::splat(1.0));
                self.pan_norm += delta;
            }
        }
        if resp.double_clicked() {
            self.toggle_100_percent_zoom(rect.size());
        }

        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(12, 15, 22));

        if let Some(frame) = frame_opt {
            let is_preview_fallback = frame.tier == DecodeTier::Thumbnail;
            let key = GpuImageKey {
                path: frame.path.clone(),
                width: frame.width,
                height: frame.height,
                is_preview_fallback,
            };
            let cb = ViewportPaintCallback::into_paint_callback(
                rect,
                ViewportPaintCallback {
                    slot_id,
                    viewport_size: rect.size(),
                    key,
                    rgba: Arc::clone(&frame.rgba),
                    zoom: self.zoom,
                    pan_norm: self.pan_norm,
                    inspection: self.inspection,
                },
            );
            ui.painter().add(cb);

            if self.show_focus_point {
                if let Some(fp) = focus_point {
                    paint_focus_point_box(
                        &ui.painter().with_clip_rect(rect),
                        rect,
                        frame.width,
                        frame.height,
                        self.zoom,
                        self.pan_norm,
                        fp,
                    );
                }
            }

            if is_preview_fallback {
                draw_pill(
                    ui.painter(),
                    rect.right_top() + Vec2::new(-16.0, 14.0),
                    egui::Align2::RIGHT_TOP,
                    "Upgrading full preview...",
                    Color32::from_rgba_unmultiplied(15, 23, 42, 220),
                    Color32::from_rgb(56, 189, 248),
                );
            }
        } else if let Some((_, err)) = &self.active_decode_error {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("Decode error: {err}"),
                FontId::proportional(14.0),
                Color32::from_rgb(248, 113, 113),
            );
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Decoding image...",
                FontId::proportional(14.0),
                Color32::from_rgb(148, 163, 184),
            );
        }

        if let Some(title) = banner {
            draw_pill(
                ui.painter(),
                rect.left_top() + Vec2::new(14.0, 14.0),
                egui::Align2::LEFT_TOP,
                &title,
                Color32::from_rgba_unmultiplied(11, 15, 24, 210),
                Color32::from_rgb(226, 232, 240),
            );
        }
    }

    fn render_grid_view(&mut self, ui: &mut egui::Ui) {
        let total = self.tab().visible_indices.len();
        if total == 0 {
            ui.centered_and_justified(|ui| {
                ui.label("No images match the current filter.");
            });
            return;
        }

        let card_w = 210.0f32;
        let card_h = 188.0f32;
        let spacing = 12.0f32;
        let avail_w = ui.available_width().max(card_w);
        let cols = ((avail_w / (card_w + spacing)).floor() as usize).max(1);
        let rows = total.div_ceil(cols);

        let mut clicked_pos = None;
        let mut double_clicked = false;
        let mut quick_flag: Option<(usize, CullFlag)> = None;
        let mut context_action: Option<ThumbContextAction> = None;
        let mut missing_enqueue: Vec<(usize, PathBuf, String)> = Vec::new();
        let selected_pos = self.tab().selected_visible_pos;

        egui::ScrollArea::vertical()
            .id_salt(("grid_scroll", self.tab().id))
            .show_rows(ui, card_h + spacing, rows, |ui, row_range| {
                let vis_start = row_range.start * cols;
                let vis_end = (row_range.end * cols).min(total.saturating_sub(1));
                self.pipeline.update_visible_thumb_range(vis_start, vis_end);

                for r in row_range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        for c in 0..cols {
                            let vis_pos = r * cols + c;
                            if vis_pos >= total {
                                break;
                            }
                            let entry_idx = self.tabs[self.active_tab_idx].visible_indices[vis_pos];
                            let entry = &self.tabs[self.active_tab_idx].all_entries[entry_idx];
                            let is_sel = vis_pos == selected_pos;

                            let (card_rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                            if resp.clicked() {
                                clicked_pos = Some(vis_pos);
                            }
                            if resp.double_clicked() {
                                clicked_pos = Some(vis_pos);
                                double_clicked = true;
                            }
                            resp.context_menu(|ui| {
                                render_thumb_context_menu(ui, entry_idx, entry, &mut context_action);
                            });

                            let border = if is_sel {
                                Color32::from_rgb(56, 189, 248)
                            } else {
                                match entry.flag {
                                    CullFlag::Picked => Color32::from_rgb(16, 185, 129),
                                    CullFlag::Rejected => Color32::from_rgb(239, 68, 68),
                                    CullFlag::Unmarked => Color32::from_rgb(42, 54, 74),
                                }
                            };

                            ui.painter().rect_filled(
                                card_rect,
                                CornerRadius::same(8),
                                Color32::from_rgb(18, 24, 36),
                            );

                            let img_rect = Rect::from_min_max(
                                card_rect.min + Vec2::new(6.0, 6.0),
                                Pos2::new(card_rect.max.x - 6.0, card_rect.max.y - 34.0),
                            );
                            if let Some(tex) = self.thumb_textures.get(&entry.path) {
                                paint_fit_texture(ui.painter(), img_rect, tex);
                            } else {
                                if let Some(cached_frame) =
                                    self.pipeline.get_cached_thumbnail(&entry.path)
                                {
                                    self.pending_thumb_frames
                                        .entry(entry.path.clone())
                                        .or_insert(cached_frame);
                                } else {
                                    missing_enqueue.push((
                                        vis_pos,
                                        entry.path.clone(),
                                        entry.fingerprint(),
                                    ));
                                }
                                ui.painter().rect_filled(
                                    img_rect,
                                    CornerRadius::same(4),
                                    Color32::from_rgb(25, 32, 46),
                                );
                            }

                            let footer_rect = Rect::from_min_max(
                                Pos2::new(card_rect.min.x + 8.0, card_rect.max.y - 30.0),
                                card_rect.max - Vec2::new(8.0, 4.0),
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(truncate_middle(&entry.file_name, 14))
                                            .size(11.5),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("✕").clicked() {
                                                quick_flag = Some((entry_idx, CullFlag::Rejected));
                                            }
                                            if ui.small_button("✓").clicked() {
                                                quick_flag = Some((entry_idx, CullFlag::Picked));
                                            }
                                        },
                                    );
                                });
                            });

                            ui.painter().rect_stroke(
                                card_rect,
                                CornerRadius::same(8),
                                Stroke::new(if is_sel { 2.5 } else { 1.0 }, border),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
                    ui.add_space(spacing);
                }
            });

        if !missing_enqueue.is_empty() {
            self.pipeline
                .enqueue_thumbnails(self.thumb_epoch, &missing_enqueue);
        }

        if let Some((idx, flag)) = quick_flag {
            if self.tab().selected_all_index() == Some(idx) {
                self.set_current_flag(flag);
            } else {
                let tab = self.tab_mut();
                if let Some(e) = tab.all_entries.get_mut(idx) {
                    e.flag = flag;
                    tab.session_dirty = true;
                }
                if tab.filter_mode != FilterMode::All {
                    tab.rebuild_visible_list(None);
                }
            }
        }
        if let Some(pos) = clicked_pos {
            self.select_pos(pos, true);
            if double_clicked {
                if let Some(path) = self.tab().selected_entry().map(|e| e.path.clone()) {
                    self.open_in_configured_double_click_app(&path);
                }
            }
        }
        if let Some(action) = context_action {
            self.apply_thumb_context_action(action);
        }
    }

    fn apply_thumb_context_action(&mut self, action: ThumbContextAction) {
        match action {
            ThumbContextAction::SetFlag(idx, flag) => {
                let tab = self.tab_mut();
                if let Some(e) = tab.all_entries.get_mut(idx) {
                    e.flag = flag;
                    tab.session_dirty = true;
                }
                if tab.filter_mode != FilterMode::All {
                    tab.rebuild_visible_list(None);
                    self.trigger_current_decode();
                }
            }
            ThumbContextAction::SetRating(idx, rating) => {
                let tab = self.tab_mut();
                if let Some(e) = tab.all_entries.get_mut(idx) {
                    e.rating = rating.min(5);
                    tab.session_dirty = true;
                }
                if matches!(tab.filter_mode, FilterMode::MinStars(_)) {
                    tab.rebuild_visible_list(None);
                    self.trigger_current_decode();
                }
            }
            ThumbContextAction::PinCompare(path, name) => {
                let focus = self
                    .tab()
                    .all_entries
                    .iter()
                    .find(|e| e.path == path)
                    .and_then(|e| e.exif.focus_point);
                self.pin_compare_image(path, focus);
                self.set_toast(format!("Pinned {name} for Compare"), false);
            }
            ThumbContextAction::EditInRawSuiteDevelop(path) => {
                self.launch_rawsuite_develop(&path);
            }
            ThumbContextAction::EditInLightroom(path) => {
                self.launch_lightroom(&path);
            }
            ThumbContextAction::OpenContainingFolder(path) => {
                open_containing_folder(&path);
            }
            ThumbContextAction::TrashSingle(idx, path) => {
                if let Some(vis_pos) = self
                    .tab()
                    .visible_indices
                    .iter()
                    .position(|&i| i == idx)
                {
                    self.select_pos(vis_pos, false);
                }
                self.pending_trash_modal = Some(PendingTrashModal {
                    kind: TrashBatchKind::CurrentOnly,
                    targets: vec![path],
                });
            }
        }
    }

    fn render_modals(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some(modal) = &self.pending_trash_modal {
            let count = modal.targets.len();
            let title = modal.kind.title().to_string();
            let preview_names: Vec<String> = modal
                .targets
                .iter()
                .take(18)
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .collect();

            let mut confirm = false;
            let mut cancel = false;

            egui::Window::new(format!("🗑 {title}"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .fixed_size(Vec2::new(470.0, 320.0))
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Move {count} file(s) to the Windows Recycle Bin?"
                        ))
                        .size(16.0)
                        .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Safety Guarantee: RawSuite: Pick NEVER permanently deletes files. You can restore any trashed photo from the Recycle Bin.",
                        )
                        .size(12.0)
                        .color(Color32::from_rgb(52, 211, 153)),
                    );
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for name in &preview_names {
                                ui.label(RichText::new(format!("• {name}")).monospace().size(12.0));
                            }
                            if count > preview_names.len() {
                                ui.label(
                                    RichText::new(format!(
                                        "... and {} more file(s)",
                                        count - preview_names.len()
                                    ))
                                    .italics(),
                                );
                            }
                        });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let ok_btn = egui::Button::new(
                            RichText::new(format!("Move {count} to Recycle Bin [D]"))
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(185, 28, 28))
                        .min_size(Vec2::new(210.0, 36.0));
                        if ui.add(ok_btn).clicked()
                            || ctx.input(|i| i.key_pressed(egui::Key::D))
                        {
                            confirm = true;
                        }
                        if ui
                            .add(egui::Button::new("Cancel [Esc]").min_size(Vec2::new(110.0, 36.0)))
                            .clicked()
                        {
                            cancel = true;
                        }
                    });
                });

            if confirm {
                self.start_pending_trash(ctx);
            } else if cancel {
                self.pending_trash_modal = None;
            }
        }

        if let Some(launch) = &self.rawsuite_develop_launch {
            let editor = launch.editor_name.clone();
            let name = launch.image_name.clone();
            let mut dismiss = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            egui::Window::new(format!("Opening in {editor}"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .fixed_size(Vec2::new(360.0, 96.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(20.0));
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!("Opening {name} in {editor}..."))
                                    .size(13.5)
                                    .strong(),
                            );
                            ui.label(
                                RichText::new("Launching external RAW editor...")
                                    .size(11.5)
                                    .color(Color32::from_rgb(160, 170, 185)),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Dismiss").clicked() {
                            dismiss = true;
                        }
                    });
                });
            if dismiss {
                self.rawsuite_develop_launch = None;
            }
        }

        if let Some(job) = &self.active_trash_job {
            if let Ok(outcome) = job.rx.try_recv() {
                let tab_id = job.tab_id;
                self.active_trash_job = None;
                self.finish_trash_job(tab_id, outcome, frame.wgpu_render_state());
            } else {
                let done = job.done.load(std::sync::atomic::Ordering::Relaxed);
                let total = job.total.max(1);
                let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                egui::Window::new("🗑 Moving to Recycle Bin...")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .fixed_size(Vec2::new(380.0, 110.0))
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(20.0));
                            ui.label(
                                RichText::new(format!(
                                    "Moving {done} / {total} file(s) to Recycle Bin..."
                                ))
                                .size(14.0)
                                .strong(),
                            );
                        });
                        ui.add_space(10.0);
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .animate(true)
                                .show_percentage(),
                        );
                    });
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        if self.show_help_modal {
            let mut open = self.show_help_modal;
            egui::Window::new("RawSuite: Pick Keyboard Shortcuts")
                .open(&mut open)
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    egui::Grid::new("help_keys_grid")
                        .num_columns(2)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            for (k, d) in [
                                ("← / → / Space", "Previous / Next image"),
                                ("PageUp / PageDown / Home / End", "Jump 10 images or start/end"),
                                ("P / X / U", "Flag (Pick) / Reject / Unmark"),
                                ("Shift + P / Shift + X", "Unpick / Unreject"),
                                ("1 .. 5 / 0", "Set 1–5 star rating / Clear rating"),
                                ("Delete / Backspace", "Move current image to Recycle Bin"),
                                ("Ctrl + Backspace", "Move all Rejected to Recycle Bin"),
                                ("Ctrl + Shift + Backspace", "Move all Flagged to Recycle Bin"),
                                ("Ctrl + Alt + Backspace", "Move all Unmarked to Recycle Bin"),
                                ("E / G / C", "Loupe / Grid / 2-Up Compare mode"),
                                ("Shift + C", "Pin current photo as Compare A"),
                                ("Z / Double-click / F", "Toggle 1:1 (100%) zoom / Fit screen"),
                                ("R", "Toggle Full RAW sensor demosaicing"),
                                ("K / J", "Toggle GPU Focus Peaking / Clip Warning"),
                                ("I / B / A", "Toggle Inspector / Filmstrip / Auto-Advance"),
                                ("F11 / Esc", "Toggle Fullscreen / Exit Fullscreen"),
                                ("F5", "Refresh active folder"),
                                ("Swipe Left / Right", "Next / Previous image (when Fit)"),
                                ("Ctrl + O / Ctrl + T / Ctrl + W", "Open in tab / New tab / Close tab"),
                                ("Ctrl + E / Ctrl + ,", "Edit in RawSuite: Develop / Settings"),
                            ] {
                                ui.label(RichText::new(k).monospace().strong());
                                ui.label(d);
                                ui.end_row();
                            }
                        });
                });
            self.show_help_modal = open;
        }

        if self.show_about_modal {
            let mut open = self.show_about_modal;
            let about_size = Vec2::new(380.0, 230.0);
            egui::Window::new("About RawSuite: Pick")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .movable(true)
                .default_pos(ctx.content_rect().center() - about_size * 0.5)
                .default_size(about_size)
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(350.0, 190.0));
                    ui.vertical_centered(|ui| {
                        if let Some(logo) = &self.splash_logo {
                            ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(64.0)));
                            ui.add_space(8.0);
                        }
                        ui.label(RichText::new("RawSuite: Pick").strong().size(18.0));
                        ui.label(
                            RichText::new("High-Speed RAW Photo Culling & Inspection")
                                .size(12.0)
                                .color(Color32::from_rgb(160, 170, 185)),
                        );
                        ui.add_space(10.0);
                        ui.label(RichText::new("Rakesh Malik © 2026").strong().size(13.0));
                        ui.label(
                            RichText::new("Co-authored by Gemini 4 Hydrogen")
                                .size(12.0)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!("v{} · {}", env!("CARGO_PKG_VERSION"), self.gpu_summary))
                                .size(11.0)
                                .weak(),
                        );
                    });
                });
            self.show_about_modal = open;
        }

        if self.show_preferences_modal {
            let mut open = self.show_preferences_modal;
            let pref_size = Vec2::new(700.0, 440.0);
            egui::Window::new("⚙ Settings")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .movable(true)
                .default_pos(ctx.content_rect().center() - pref_size * 0.5)
                .default_size(pref_size)
                .min_size(Vec2::new(600.0, 360.0))
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(660.0, 400.0));
                    let card_frame = || {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(24, 30, 43))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(44, 53, 72)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(14, 10))
                    };

                    ui.horizontal_top(|ui| {
                        // Left sidebar tabs
                        ui.vertical(|ui| {
                            ui.set_width(152.0);
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("Settings")
                                    .size(11.5)
                                    .color(Color32::from_rgb(148, 163, 184)),
                            );
                            ui.add_space(4.0);
                            for (tab, label) in [
                                (PrefsTab::ExternalEditors, "External Editors"),
                                (PrefsTab::Workspace, "Workspace"),
                            ] {
                                let selected = self.prefs_tab == tab;
                                let btn = egui::Button::new(
                                    RichText::new(label).size(13.0).color(if selected {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(203, 213, 225)
                                    }),
                                )
                                .fill(if selected {
                                    Color32::from_rgb(46, 56, 76)
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(6));
                                if ui.add_sized(Vec2::new(144.0, 30.0), btn).clicked() {
                                    self.prefs_tab = tab;
                                }
                            }
                        });

                        ui.separator();

                        // Right content area (explicit vertical layout inside ScrollArea!)
                        let right_w = ui.available_width().max(430.0);
                        let right_h = ui.available_height().max(370.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(right_w, right_h),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width() - 8.0);
                                        match self.prefs_tab {
                                PrefsTab::ExternalEditors => {
                                    ui.label(RichText::new("External Editors").strong().size(18.0));
                                    ui.label(
                                        RichText::new("Configure external RAW editors and double-click launch behavior.")
                                            .size(12.0)
                                            .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.add_space(12.0);

                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("RawSuite: Develop").strong().size(13.5));
                                            let valid = self
                                                .profile
                                                .rawsuite_develop_path
                                                .as_ref()
                                                .is_some_and(|p| p.is_file());
                                            if valid {
                                                ui.label(
                                                    RichText::new("● Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("● Not found")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(251, 191, 36)),
                                                );
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let edit = ui.add(
                                                egui::TextEdit::singleline(&mut self.rawsuite_develop_path_buf)
                                                    .hint_text("Path to rawsuite-develop executable...")
                                                    .desired_width((ui.available_width() - 170.0).max(160.0)),
                                            );
                                            if edit.changed() {
                                                let trimmed = self.rawsuite_develop_path_buf.trim();
                                                self.profile.rawsuite_develop_path = if trimmed.is_empty() {
                                                    None
                                                } else {
                                                    Some(PathBuf::from(trimmed))
                                                };
                                                self.profile_dirty = true;
                                            }
                                            if ui.button("Browse...").clicked() {
                                                if let Some(file) = rfd::FileDialog::new().pick_file() {
                                                    self.rawsuite_develop_path_buf =
                                                        file.to_string_lossy().to_string();
                                                    self.profile.rawsuite_develop_path = Some(file);
                                                    self.profile_dirty = true;
                                                }
                                            }
                                            if ui.button("Auto-Detect").clicked() {
                                                if let Some(found) = autodetect_rawsuite_develop_path() {
                                                    self.rawsuite_develop_path_buf =
                                                        found.to_string_lossy().to_string();
                                                    self.profile.rawsuite_develop_path = Some(found);
                                                    self.profile_dirty = true;
                                                    self.set_toast("Detected RawSuite: Develop executable.", false);
                                                } else {
                                                    self.set_toast("Could not auto-detect RawSuite: Develop.", true);
                                                }
                                            }
                                        });
                                    });

                                    ui.add_space(8.0);
                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("Adobe Lightroom").strong().size(13.5));
                                            let lr_valid = self
                                                .profile
                                                .lightroom_path
                                                .as_ref()
                                                .is_some_and(|p| p.is_file());
                                            if lr_valid {
                                                ui.label(
                                                    RichText::new("● Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("● Not found")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(251, 191, 36)),
                                                );
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let edit = ui.add(
                                                egui::TextEdit::singleline(&mut self.lightroom_path_buf)
                                                    .hint_text("Path to Lightroom executable...")
                                                    .desired_width((ui.available_width() - 170.0).max(160.0)),
                                            );
                                            if edit.changed() {
                                                let trimmed = self.lightroom_path_buf.trim();
                                                self.profile.lightroom_path = if trimmed.is_empty() {
                                                    None
                                                } else {
                                                    Some(PathBuf::from(trimmed))
                                                };
                                                self.profile_dirty = true;
                                            }
                                            if ui.button("Browse...").clicked() {
                                                if let Some(file) = rfd::FileDialog::new().pick_file() {
                                                    self.lightroom_path_buf =
                                                        file.to_string_lossy().to_string();
                                                    self.profile.lightroom_path = Some(file);
                                                    self.profile_dirty = true;
                                                }
                                            }
                                            if ui.button("Auto-Detect").clicked() {
                                                if let Some(found) = autodetect_lightroom_path() {
                                                    self.lightroom_path_buf =
                                                        found.to_string_lossy().to_string();
                                                    self.profile.lightroom_path = Some(found);
                                                    self.profile_dirty = true;
                                                    self.set_toast("Detected Lightroom executable.", false);
                                                } else {
                                                    self.set_toast("Could not auto-detect Lightroom.", true);
                                                }
                                            }
                                        });
                                    });

                                    ui.add_space(8.0);
                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new("Thumbnail Double-Click Action")
                                                        .strong()
                                                        .size(13.0),
                                                );
                                                ui.label(
                                                    RichText::new("Choose what opens when double-clicking a thumbnail.")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(148, 163, 184)),
                                                );
                                            });
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                egui::ComboBox::from_id_salt("thumb_dblclick_combo")
                                                    .selected_text(match self.thumb_double_click_app {
                                                        ThumbDoubleClickTarget::RawSuiteDevelop => "RawSuite: Develop",
                                                        ThumbDoubleClickTarget::Lightroom => "Lightroom",
                                                        ThumbDoubleClickTarget::LoupeView => "Loupe View",
                                                    })
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(
                                                            &mut self.thumb_double_click_app,
                                                            ThumbDoubleClickTarget::RawSuiteDevelop, "RawSuite: Develop",
                                                        );
                                                        ui.selectable_value(
                                                            &mut self.thumb_double_click_app,
                                                            ThumbDoubleClickTarget::Lightroom,
                                                            "Lightroom",
                                                        );
                                                        ui.selectable_value(
                                                            &mut self.thumb_double_click_app,
                                                            ThumbDoubleClickTarget::LoupeView,
                                                            "Loupe View",
                                                        );
                                                    });
                                            });
                                        });
                                    });
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Culling Behavior")
                                            .strong()
                                            .size(14.0),
                                    );
                                    ui.add_space(6.0);
                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.checkbox(
                                            &mut self.auto_advance,
                                            "Auto-advance to next photo after flagging or rating [A]",
                                        );
                                        ui.label(
                                            RichText::new("Automatically moves selection to the next image after Pick (P), Reject (X), Unmark (U), or Star Rating (1–5).")
                                                .size(11.5)
                                                .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                    });
                                }
                                PrefsTab::Workspace => {
                                    ui.label(
                                        RichText::new("Workspace & Behavior")
                                            .strong()
                                            .size(14.0),
                                    );
                                    ui.add_space(6.0);
                                    ui.checkbox(
                                        &mut self.auto_advance,
                                        "Auto-advance after flagging or rating [A]",
                                    );
                                    ui.checkbox(
                                        &mut self.show_focus_point,
                                        "Show camera AF focus point box",
                                    );
                                    ui.checkbox(
                                        &mut self.subject_tracking_zoom,
                                        "Subject-tracking zoom on double-click & navigation",
                                    );
                                    if ui
                                        .checkbox(
                                            &mut self.load_full_res_on_zoom,
                                            "Load Full Res (1:1) on zoom (slower, high RAM)",
                                        )
                                        .changed()
                                    {
                                        self.trigger_current_decode();
                                    }
                                    if ui
                                        .checkbox(
                                            &mut self.full_raw_demosaic,
                                            "Full 16-bit RAW sensor demosaicing [R]",
                                        )
                                        .changed()
                                    {
                                        self.trigger_current_decode();
                                    }
                                    ui.add_space(10.0);
                                    ui.label(RichText::new("Visible Panels").strong().size(13.0));
                                    ui.add_space(4.0);
                                    ui.checkbox(&mut self.show_tab_bar, "Tab bar");
                                    ui.checkbox(&mut self.show_top_toolbar, "Toolbar");
                                    ui.checkbox(&mut self.show_action_dock, "Action dock");
                                    ui.checkbox(&mut self.show_folder_tree, "Folders tree");
                                    ui.checkbox(&mut self.show_filmstrip, "Filmstrip [B]");
                                    ui.checkbox(&mut self.show_inspector, "Inspector [I]");
                                }
                                        }
                                    });
                            },
                        );
                    });
                });
            self.show_preferences_modal = open;
        }
    }

    fn cached_dir_info(&mut self, dir: &Path) -> (Vec<PathBuf>, usize) {
        if let Some(cached) = self.dir_tree_cache.get(dir) {
            return cached.clone();
        }
        let mut subdirs = Vec::new();
        let mut photo_count = 0usize;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let Some(name) = p.file_name().map(|n| n.to_string_lossy()) else {
                    continue;
                };
                if name.starts_with('.') || name.starts_with('$') {
                    continue;
                }
                let Ok(ft) = e.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    subdirs.push(p);
                } else if ft.is_file() {
                    if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
                        if rawsuite_pick_io::scanner::is_supported_extension(
                            &ext.to_ascii_lowercase(),
                        ) {
                            photo_count += 1;
                        }
                    }
                }
            }
        }
        subdirs.sort_by(|a, b| {
            a.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
                .cmp(
                    &b.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
        });
        let entry = (subdirs, photo_count);
        self.dir_tree_cache.insert(dir.to_path_buf(), entry.clone());
        entry
    }

    fn render_dir_node(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        path: &Path,
        label: &str,
        current_canon: Option<&Path>,
    ) {
        let dir_canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let is_current = current_canon == Some(dir_canon.as_path());
        let is_ancestor = current_canon.is_some_and(|c| c.starts_with(&dir_canon) && c != dir_canon);
        let (subdirs, photo_count) = self.cached_dir_info(path);
        let display_label = if photo_count > 0 {
            format!("{label} ({photo_count})")
        } else {
            label.to_string()
        };
        let id = ui.make_persistent_id(("sc_dir_tree", path));

        if subdirs.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                let text = if is_current {
                    RichText::new(&display_label).strong().color(Color32::from_rgb(100, 180, 255))
                } else {
                    RichText::new(&display_label)
                };
                let resp = ui.selectable_label(is_current, text);
                if is_current && self.scroll_folder_tree_to_active {
                    resp.scroll_to_me(Some(egui::Align::Center));
                }
                if resp.clicked() {
                    self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
                } else if resp.middle_clicked() {
                    self.open_folder_tab(path.to_path_buf(), true, ctx.clone());
                }
                resp.context_menu(|ui| {
                    if ui.button("Open in Current Tab").clicked() {
                        self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
                        ui.close();
                    }
                    if ui.button("Open in New Tab").clicked() {
                        self.open_folder_tab(path.to_path_buf(), true, ctx.clone());
                        ui.close();
                    }
                });
            });
            return;
        }

        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            is_ancestor || is_current,
        );
        if is_ancestor {
            state.set_open(true);
        }

        let header_resp = state.show_header(ui, |ui| {
            let text = if is_current {
                RichText::new(&display_label).strong().color(Color32::from_rgb(100, 180, 255))
            } else {
                RichText::new(&display_label)
            };
            let resp = ui.selectable_label(is_current, text);
            if is_current && self.scroll_folder_tree_to_active {
                resp.scroll_to_me(Some(egui::Align::Center));
            }
            if resp.clicked() {
                self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
            } else if resp.middle_clicked() {
                self.open_folder_tab(path.to_path_buf(), true, ctx.clone());
            }
            resp.context_menu(|ui| {
                if ui.button("Open in Current Tab").clicked() {
                    self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
                    ui.close();
                }
                if ui.button("Open in New Tab").clicked() {
                    self.open_folder_tab(path.to_path_buf(), true, ctx.clone());
                    ui.close();
                }
                ui.separator();
                if ui.button("Refresh Subfolders").clicked() {
                    self.dir_tree_cache.remove(path);
                    ui.close();
                }
            });
        });

        header_resp.body(|ui| {
            for child in subdirs {
                let child_label = child
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| child.display().to_string());
                self.render_dir_node(ui, ctx, &child, &child_label, current_canon);
            }
        });
    }

    fn render_folder_tree_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let current_folder = self.tab().folder.clone();
        let current_canon = current_folder
            .as_ref()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        egui::CollapsingHeader::new(RichText::new("Folders").strong())
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(cur) = &current_folder {
                        ui.label(
                            RichText::new(
                                cur.file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| cur.display().to_string()),
                            )
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("↻")
                            .on_hover_text("Refresh folder tree")
                            .clicked()
                        {
                            self.dir_tree_cache.clear();
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        #[cfg(windows)]
                        {
                            for letter in 'A'..='Z' {
                                let root = PathBuf::from(format!("{letter}:\\"));
                                if root.is_dir() {
                                    let label = format!("{letter}:");
                                    self.render_dir_node(
                                        ui,
                                        ctx,
                                        &root,
                                        &label,
                                        current_canon.as_deref(),
                                    );
                                }
                            }
                        }
                        #[cfg(not(windows))]
                        {
                            let root = PathBuf::from("/");
                            self.render_dir_node(ui, ctx, &root, "/", current_canon.as_deref());
                        }
                    });
            });
        self.scroll_folder_tree_to_active = false;
    }
}

impl eframe::App for RawSuitePickApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_background(&ctx);

        if self.show_splash {
            self.handle_keyboard(&ctx, ctx.content_rect().size());
            if self.show_splash
                && (self.splash_started_at.elapsed() < SPLASH_MIN_DURATION || self.tab().is_scanning)
            {
                self.render_splash_overlay(ui);
                return;
            }
            self.show_splash = false;
        }

        let prev_search = self.tab().search_query.clone();

        if self.show_tab_bar {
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

        if self.show_top_toolbar {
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

        if self.show_folder_tree {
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

        if self.show_inspector {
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

        if self.show_filmstrip {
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
                - if self.show_folder_tree {
                    self.folder_tree_width + 5.0
                } else {
                    0.0
                }
                - if self.show_inspector {
                    self.inspector_width + 5.0
                } else {
                    0.0
                })
            .max(320.0),
            (ctx.content_rect().height()
                - if self.show_filmstrip {
                    self.filmstrip_height + 134.0
                } else {
                    134.0
                })
            .max(240.0),
        );

        if self.show_action_dock {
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
                ViewMode::Loupe | ViewMode::Compare => {
                    actual_vp = self.render_loupe_or_compare(ui);
                }
                ViewMode::Grid => {
                    actual_vp = ui.available_size();
                    self.render_grid_view(ui);
                }
            });

        self.handle_keyboard(&ctx, actual_vp);
        self.render_modals(&ctx, frame);
        let closing = ctx.input(|i| i.viewport().close_requested());
        self.sync_user_profile(&ctx, closing);
        if closing {
            self.flush_all_sessions();
        }

        if let Some(toast) = &self.toast {
            if Instant::now() < toast.expires_at {
                egui::Area::new(egui::Id::unique("toast_banner"))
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
                                ui.label(RichText::new(&toast.message).color(Color32::WHITE));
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
        let _ = save_user_profile(&self.profile);
    }
}

fn default_test_images_folder() -> Option<PathBuf> {
    let local = PathBuf::from("resources/test-images");
    if local.is_dir() {
        return Some(local);
    }
    None
}

fn apply_darkroom_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(16, 21, 32);
    visuals.panel_fill = Color32::from_rgb(14, 18, 28);
    visuals.faint_bg_color = Color32::from_rgb(20, 27, 40);
    visuals.extreme_bg_color = Color32::from_rgb(9, 12, 18);
    visuals.selection.bg_fill = Color32::from_rgb(14, 116, 144);
    ctx.set_visuals(visuals);
}

fn load_rgba_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

fn paint_fit_texture(painter: &egui::Painter, rect: Rect, tex: &egui::TextureHandle) {
    let sz = tex.size_vec2();
    if sz.x <= 0.0 || sz.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / sz.x).min(rect.height() / sz.y);
    let draw_sz = sz * scale;
    let draw_rect = Rect::from_center_size(rect.center(), draw_sz);
    painter.image(
        tex.id(),
        draw_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn draw_pill(
    painter: &egui::Painter,
    anchor_pos: Pos2,
    align: egui::Align2,
    text: &str,
    bg: Color32,
    fg: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(12.0), fg);
    let pad = Vec2::new(10.0, 5.0);
    let size = galley.size() + pad * 2.0;
    let rect = align.anchor_size(anchor_pos, size);
    painter.rect_filled(rect, CornerRadius::same(7), bg);
    painter.galley(rect.min + pad, galley, fg);
}

fn draw_histogram(ui: &mut egui::Ui, stats: &ImageStats) {
    let height = 74.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(9, 12, 18));

    let max_val = (stats.max_bin as f32).ln_1p().max(1.0);
    let dx = rect.width() / 256.0;

    let draw_channel = |bins: &[u32; 256], color: Color32| {
        let mut pts = Vec::with_capacity(256);
        for (i, &cnt) in bins.iter().enumerate() {
            let norm = (cnt as f32).ln_1p() / max_val;
            let x = rect.min.x + i as f32 * dx;
            let y = rect.max.y - 4.0 - norm * (rect.height() - 8.0);
            pts.push(Pos2::new(x, y));
        }
        ui.painter().add(egui::Shape::line(pts, Stroke::new(1.15, color)));
    };

    draw_channel(&stats.r, Color32::from_rgba_unmultiplied(248, 113, 113, 175));
    draw_channel(&stats.g, Color32::from_rgba_unmultiplied(74, 222, 128, 175));
    draw_channel(&stats.b, Color32::from_rgba_unmultiplied(96, 165, 250, 175));
    draw_channel(&stats.luma, Color32::from_rgba_unmultiplied(226, 232, 240, 200));
}

fn kv_row(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.label(
        RichText::new(k)
            .size(11.5)
            .color(Color32::from_rgb(148, 163, 184)),
    );
    ui.label(
        RichText::new(v)
            .size(11.5)
            .color(Color32::from_rgb(226, 232, 240)),
    );
    ui.end_row();
}

fn paint_star(
    painter: &egui::Painter,
    center: Pos2,
    outer_r: f32,
    fill: Option<Color32>,
    stroke: Stroke,
) {
    let inner_r = outer_r * 0.42;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        pts.push(Pos2::new(
            center.x + r * angle.cos(),
            center.y + r * angle.sin(),
        ));
    }
    if let Some(fill_col) = fill {
        let mut mesh = egui::epaint::Mesh::default();
        mesh.colored_vertex(center, fill_col);
        for &p in &pts {
            mesh.colored_vertex(p, fill_col);
        }
        for i in 0..10u32 {
            let next = (i + 1) % 10;
            mesh.add_triangle(0, 1 + i, 1 + next);
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    if stroke.width > 0.0 && stroke.color != Color32::TRANSPARENT {
        painter.add(egui::Shape::closed_line(pts, stroke));
    }
}

fn paint_focus_point_box(
    painter: &egui::Painter,
    rect: Rect,
    img_w: u32,
    img_h: u32,
    zoom: f32,
    pan_norm: Vec2,
    fp: FocusPoint,
) {
    let vp_w = rect.width().max(1.0);
    let vp_h = rect.height().max(1.0);
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;

    let fit_scale = (vp_w / iw).min(vp_h / ih);
    let draw_w = iw * fit_scale * zoom;
    let draw_h = ih * fit_scale * zoom;

    let uv_scale_x = draw_w / vp_w;
    let uv_scale_y = draw_h / vp_h;
    let uv_off_x = 0.5 - uv_scale_x * 0.5 + pan_norm.x;
    let uv_off_y = 0.5 - uv_scale_y * 0.5 + pan_norm.y;

    let screen_uv_x = fp.norm_x * uv_scale_x + uv_off_x;
    let screen_uv_y = fp.norm_y * uv_scale_y + uv_off_y;
    let center = Pos2::new(
        rect.min.x + screen_uv_x * vp_w,
        rect.min.y + screen_uv_y * vp_h,
    );

    let box_w = fp
        .box_w
        .map(|w| w * draw_w)
        .unwrap_or_else(|| (draw_w.min(draw_h) * 0.045).clamp(22.0, 72.0));
    let box_h = fp
        .box_h
        .map(|h| h * draw_h)
        .unwrap_or(box_w);

    let af_rect = Rect::from_center_size(center, Vec2::new(box_w, box_h));
    painter.rect_stroke(
        af_rect,
        CornerRadius::same(2),
        Stroke::new(3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170)),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        af_rect,
        CornerRadius::same(2),
        Stroke::new(1.75, Color32::from_rgb(74, 222, 128)),
        egui::StrokeKind::Outside,
    );
}

fn compute_main_decode_tier(
    full_raw_demosaic: bool,
    load_full_res_on_zoom: bool,
    fit_mode: bool,
    zoom: f32,
) -> DecodeTier {
    if full_raw_demosaic {
        DecodeTier::FullRaw
    } else if load_full_res_on_zoom && !fit_mode && zoom >= 1.15 {
        DecodeTier::FullRes
    } else {
        DecodeTier::Preview
    }
}

fn filmstrip_step_changed(prev_step_w: f32, new_step_w: f32) -> bool {
    prev_step_w > 0.0 && (prev_step_w - new_step_w).abs() > 0.5 || prev_step_w <= 0.0
}

fn filmstrip_card_height(available_height: f32) -> f32 {
    // Reserve space for the non-floating scrollbar (~14px) + card padding so the panel remains resizable.
    (available_height - 24.0).clamp(54.0, 220.0)
}

fn configure_always_visible_scrollbar(style: &mut egui::Style) {
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 10.0;
    style.spacing.scroll.dormant_background_opacity = 0.35;
    style.spacing.scroll.dormant_handle_opacity = 0.75;
    style.spacing.scroll.active_handle_opacity = 1.0;
}

fn filmstrip_card_rect(
    strip_min: Pos2,
    vis_pos: usize,
    card_w: f32,
    card_h: f32,
    spacing: f32,
) -> Rect {
    let x = strip_min.x + vis_pos as f32 * (card_w + spacing);
    Rect::from_min_size(Pos2::new(x, strip_min.y + 3.0), Vec2::new(card_w, card_h))
}

fn truncate_middle(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 6 {
        return s.to_string();
    }
    let keep = (max_chars - 3) / 2;
    let tail = max_chars - 3 - keep;
    let head_s: String = chars[..keep].iter().collect();
    let tail_s: String = chars[chars.len() - tail..].iter().collect();
    format!("{head_s}...{tail_s}")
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
            file_size: 1000,
            modified_epoch_secs: 0,
            exif: ExifSummary::default(),
            exif_loaded: true,
            flag,
            rating: 0,
        }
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
        assert_eq!(tab.selected_entry().map(|e| e.file_name.as_str()), Some("C.ARW"));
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

        assert_eq!(tab.selected_entry().map(|e| e.file_name.as_str()), Some("C.ARW"));
        assert_eq!(tab.selected_visible_pos, 1);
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
        assert_eq!(tab.selected_entry().map(|e| e.file_name.as_str()), Some("A.ARW"));

        let (rebuilt, step) = tab.apply_flag(CullFlag::Rejected, true);
        assert!(rebuilt);
        assert!(!step);
        assert_eq!(tab.visible_indices.len(), 2);
        assert_eq!(tab.selected_entry().map(|e| e.file_name.as_str()), Some("B.ARW"));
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
            assert!(card_h + 18.0 <= avail, "card_h={card_h} overflows avail={avail}");
        }
    }

    #[test]
    fn filmstrip_step_changed_triggers_resync_on_resize() {
        assert!(filmstrip_step_changed(0.0, 108.0));
        assert!(!filmstrip_step_changed(108.0, 108.2));
        assert!(filmstrip_step_changed(108.0, 140.0));
    }
}
