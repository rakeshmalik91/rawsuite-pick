use super::*;

#[derive(Default)]
pub(super) struct DirTreeRenderState {
    pub move_drop: Option<(PathBuf, PathBuf)>,
    pub paste_to_dir: Option<PathBuf>,
    pub expanded_this_frame: bool,
    pub loading_ancestor: bool,
    pub scrolled_to_current: bool,
}

const FOLDER_NAV_HISTORY_CAP: usize = 64;

/// Bounded per-tab Back/Forward folder navigation history.
#[derive(Clone, Debug, Default)]
pub(super) struct FolderNavHistory {
    entries: Vec<PathBuf>,
    index: usize,
}

impl FolderNavHistory {
    pub(super) fn with_initial(folder: Option<PathBuf>) -> Self {
        let mut h = Self::default();
        if let Some(p) = folder {
            h.push(p);
        }
        h
    }

    pub(super) fn push(&mut self, folder: PathBuf) {
        let norm = normalize_path_for_compare(&folder);
        if let Some(cur) = self.entries.get(self.index)
            && normalize_path_for_compare(cur) == norm
        {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.index + 1);
        }
        self.entries.push(folder);
        if self.entries.len() > FOLDER_NAV_HISTORY_CAP {
            let excess = self.entries.len() - FOLDER_NAV_HISTORY_CAP;
            self.entries.drain(0..excess);
        }
        self.index = self.entries.len().saturating_sub(1);
    }

    pub(super) fn can_back(&self) -> bool {
        !self.entries.is_empty() && self.index > 0
    }

    pub(super) fn can_forward(&self) -> bool {
        !self.entries.is_empty() && self.index + 1 < self.entries.len()
    }

    pub(super) fn go_back(&mut self) -> Option<PathBuf> {
        if !self.can_back() {
            return None;
        }
        self.index -= 1;
        self.entries.get(self.index).cloned()
    }

    pub(super) fn go_forward(&mut self) -> Option<PathBuf> {
        if !self.can_forward() {
            return None;
        }
        self.index += 1;
        self.entries.get(self.index).cloned()
    }
}

pub(super) fn parent_folder_for(folder: Option<&Path>) -> Option<PathBuf> {
    folder?
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DriveRoot {
    pub path: PathBuf,
    pub label: String,
}

#[cfg(any(windows, test))]
pub(super) fn format_windows_drive_label(letter: char, volume_name: Option<&str>) -> String {
    match volume_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => format!("{name} ({letter}:)"),
        None => format!("{letter}:"),
    }
}

/// Enumerates mounted drive roots without touching the underlying disks (never wakes standby HDDs).
pub(super) fn mounted_drive_roots() -> Vec<DriveRoot> {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetLogicalDrives() -> u32;
        }
        // SAFETY: GetLogicalDrives takes no pointers and returns a 26-bit mask of A:..Z:.
        let mask = unsafe { GetLogicalDrives() };
        let mut roots = Vec::new();
        for i in 0..26u32 {
            if (mask & (1 << i)) != 0 {
                let letter = (b'A' + i as u8) as char;
                roots.push(DriveRoot {
                    path: PathBuf::from(format!("{letter}:\\")),
                    label: format!("{letter}:"),
                });
            }
        }
        roots
    }
    #[cfg(target_os = "macos")]
    {
        vec![DriveRoot {
            path: PathBuf::from("/"),
            label: "Macintosh HD (/)".to_string(),
        }]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        vec![DriveRoot {
            path: PathBuf::from("/"),
            label: "System (/)".to_string(),
        }]
    }
}

/// Queries volume/mount labels off the UI thread so sleeping external drives never freeze the UI.
fn resolve_drive_roots_with_labels() -> Vec<DriveRoot> {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetVolumeInformationW(
                lp_root_path_name: *const u16,
                lp_volume_name_buffer: *mut u16,
                n_volume_name_size: u32,
                lp_volume_serial_number: *mut u32,
                lp_maximum_component_length: *mut u32,
                lp_file_system_flags: *mut u32,
                lp_file_system_name_buffer: *mut u16,
                n_file_system_name_size: u32,
            ) -> i32;
        }
        let mut roots = mounted_drive_roots();
        for root in &mut roots {
            let Some(letter) = root.label.chars().next() else {
                continue;
            };
            let wide_root: Vec<u16> = root
                .path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut vol_buf = [0u16; 260];
            // SAFETY: Buffers are valid, null-terminated UTF-16 slices of the specified lengths.
            let ok = unsafe {
                GetVolumeInformationW(
                    wide_root.as_ptr(),
                    vol_buf.as_mut_ptr(),
                    vol_buf.len() as u32,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                )
            };
            if ok != 0 {
                let len = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
                let name = String::from_utf16_lossy(&vol_buf[..len]);
                root.label = format_windows_drive_label(letter, Some(&name));
            }
        }
        roots
    }
    #[cfg(target_os = "macos")]
    {
        let mut roots = mounted_drive_roots();
        if let Ok(rd) = std::fs::read_dir("/Volumes") {
            let root_canon = std::fs::canonicalize("/").ok();
            let mut extras = Vec::new();
            for entry in rd.flatten() {
                let p = entry.path();
                if let Some(rc) = &root_canon
                    && std::fs::canonicalize(&p).ok().as_ref() == Some(rc)
                {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        roots[0].label = format!("{name} (/)");
                    }
                    continue;
                }
                if p.is_dir()
                    && let Some(label) = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(ToString::to_string)
                {
                    extras.push(DriveRoot { path: p, label });
                }
            }
            extras.sort_by_key(|a| a.label.to_lowercase());
            roots.extend(extras);
        }
        roots
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut roots = mounted_drive_roots();
        let mut seen: std::collections::HashSet<PathBuf> =
            roots.iter().map(|r| r.path.clone()).collect();
        let mut extras = Vec::new();
        for base in ["/media", "/run/media", "/mnt"] {
            if let Ok(rd) = std::fs::read_dir(base) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    // `/media/$USER/<label>` and `/run/media/$USER/<label>` nest under username.
                    if base != "/mnt"
                        && let Ok(sub) = std::fs::read_dir(&p)
                    {
                        for child in sub.flatten() {
                            let cp = child.path();
                            if cp.is_dir()
                                && seen.insert(cp.clone())
                                && let Some(label) = cp
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .map(ToString::to_string)
                            {
                                extras.push(DriveRoot { path: cp, label });
                            }
                        }
                    } else if seen.insert(p.clone())
                        && let Some(label) = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(ToString::to_string)
                    {
                        extras.push(DriveRoot { path: p, label });
                    }
                }
            }
        }
        extras.sort_by_key(|a| a.label.to_lowercase());
        roots.extend(extras);
        roots
    }
}

/// Normalizes a path for in-memory tree comparisons without hitting the filesystem.
fn normalize_path_for_compare(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = if cfg!(windows) {
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            raw.into_owned()
        }
        .to_ascii_lowercase()
    } else {
        raw.into_owned()
    };
    PathBuf::from(trimmed)
}

fn read_dir_info_sync(dir: &Path) -> (Vec<PathBuf>, usize) {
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
            } else if ft.is_file()
                && let Some(ext) = p.extension().and_then(|x| x.to_str())
                && rawsuite_pick_io::scanner::is_supported_extension(&ext.to_ascii_lowercase())
            {
                photo_count += 1;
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
    (subdirs, photo_count)
}

/// Returns up to `limit` sibling folders of `image_path` — the subfolders of
/// the folder containing the image, i.e. folders that share the image's
/// parent (not folders that share the containing folder's parent) — sorted
/// by folder name (the folder tree's usual ordering, hidden/`$`-prefixed
/// names skipped). `PICKED`/`REJECTED` are excluded (case-insensitively):
/// the move menu lists those separately, directly below this list, so
/// including them here would duplicate entries.
/// Empty when `image_path` has no parent (e.g. a drive root).
pub(super) fn top_sibling_folders_of_image(image_path: &Path, limit: usize) -> Vec<PathBuf> {
    let Some(parent) = image_path.parent() else {
        return Vec::new();
    };
    let (mut subdirs, _) = read_dir_info_sync(parent);
    subdirs.retain(|p| {
        p.file_name().and_then(|n| n.to_str()).is_none_or(|name| {
            !name.eq_ignore_ascii_case("PICKED") && !name.eq_ignore_ascii_case("REJECTED")
        })
    });
    subdirs.truncate(limit);
    subdirs
}

impl RawSuitePickApp {
    fn cached_drive_roots(&mut self, ctx: &egui::Context) -> Vec<DriveRoot> {
        let need_refresh = self.cached_drive_roots_at.is_none();
        if need_refresh {
            if self.cached_drive_roots.is_empty() {
                self.cached_drive_roots = mounted_drive_roots();
            }
            self.cached_drive_roots_at = Some(Instant::now());
            if !self.drive_roots_pending {
                self.drive_roots_pending = true;
                let tx = self.drive_roots_tx.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let roots = resolve_drive_roots_with_labels();
                    let _ = tx.send(roots);
                    ctx.request_repaint();
                });
            }
        }
        self.cached_drive_roots.clone()
    }

    pub(super) fn enqueue_dir_info(&mut self, dir: &Path, ctx: &egui::Context) {
        if self.dir_tree_pending.contains(dir) {
            return;
        }
        self.dir_tree_pending.insert(dir.to_path_buf());
        let dir_owned = dir.to_path_buf();
        let tx = self.dir_tree_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (subdirs, photo_count) = read_dir_info_sync(&dir_owned);
            let _ = tx.send((dir_owned, subdirs, photo_count));
            ctx.request_repaint();
        });
    }

    pub(super) fn render_dir_node(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        path: &Path,
        label: &str,
        current_canon: Option<&Path>,
        tree_state: &mut DirTreeRenderState,
    ) {
        let dir_norm = normalize_path_for_compare(path);
        let is_current = current_canon == Some(dir_norm.as_path());
        let is_ancestor =
            current_canon.is_some_and(|c| c.starts_with(&dir_norm) && c != dir_norm);
        let cached = self.dir_tree_cache.get(path).cloned();
        let (subdirs, photo_count, is_loaded) = match cached {
            Some((subdirs, photo_count)) => (subdirs, photo_count, true),
            None => (Vec::new(), 0, false),
        };
        let has_subdirs = !is_loaded || !subdirs.is_empty();
        let effective_count = if photo_count > 0 {
            photo_count
        } else if is_current {
            self.tab().all_entries.len()
        } else {
            0
        };
        let display_label = if effective_count > 0 {
            format!("{label} ({effective_count})")
        } else {
            label.to_string()
        };
        let id = ui.make_persistent_id(("sc_dir_tree", path));
        let has_paste_file = self.has_pasteable_file();

        if is_loaded && subdirs.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                let text = if is_current {
                    RichText::new(&display_label)
                        .strong()
                        .color(Color32::from_rgb(100, 180, 255))
                } else {
                    RichText::new(&display_label)
                };
                let resp = ui.selectable_label(is_current, text);
                if is_current && self.scroll_folder_tree_to_active {
                    resp.scroll_to_me(Some(egui::Align::Center));
                    tree_state.scrolled_to_current = true;
                }
                if resp.dnd_hover_payload::<PathBuf>().is_some() {
                    ui.painter().rect_stroke(
                        resp.rect.expand(2.0),
                        CornerRadius::same(4),
                        Stroke::new(1.5, Color32::from_rgb(96, 165, 250)),
                        egui::StrokeKind::Outside,
                    );
                }
                if let Some(dropped_path) = resp.dnd_release_payload::<PathBuf>() {
                    tree_state.move_drop = Some(((*dropped_path).clone(), path.to_path_buf()));
                }
                if resp.clicked() {
                    if photo_count > 0 {
                        self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
                    }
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
if ui
                    .add_enabled(
                        has_paste_file,
                        egui::Button::new((
                            self.icons.image("paste", 14.0, Color32::WHITE),
                            " Paste File",
                        )),
                    )
                    .clicked()
                {
                    tree_state.paste_to_dir = Some(path.to_path_buf());
                    ui.close();
                }
                    ui.separator();
                    if ui
                        .button((
                            self.icons.image("folder_open", 14.0, Color32::WHITE),
                            " Open Folder in Explorer",
                        ))
                        .clicked()
                    {
                        super::win_shell::open_folder_in_explorer(path);
                        ui.close();
                    }
                    if ui.button("Open Folder in RawSuite: StarStacker").clicked() {
                        self.launch_rawsuite_starstacker(path);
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
        if self.scroll_folder_tree_to_active && is_ancestor && !state.is_open() {
            state.set_open(true);
            state.store(ui.ctx());
            tree_state.expanded_this_frame = true;
        }

        if !is_loaded && (state.is_open() || is_ancestor) {
            if is_ancestor {
                tree_state.loading_ancestor = true;
            }
            self.enqueue_dir_info(path, ctx);
        }
        let is_loading = self.dir_tree_pending.contains(path);

        let mut toggle_expand = false;
        let header_resp = state.show_header(ui, |ui| {
            let text = if is_current {
                RichText::new(&display_label)
                    .strong()
                    .color(Color32::from_rgb(100, 180, 255))
            } else {
                RichText::new(&display_label)
            };
            let resp = ui.selectable_label(is_current, text);
            if is_loading {
                ui.add(egui::Spinner::new().size(11.0));
            }
            if is_current && self.scroll_folder_tree_to_active {
                resp.scroll_to_me(Some(egui::Align::Center));
                tree_state.scrolled_to_current = true;
            }
            if resp.dnd_hover_payload::<PathBuf>().is_some() {
                ui.painter().rect_stroke(
                    resp.rect.expand(2.0),
                    CornerRadius::same(4),
                    Stroke::new(1.5, Color32::from_rgb(96, 165, 250)),
                    egui::StrokeKind::Outside,
                );
            }
            if let Some(dropped_path) = resp.dnd_release_payload::<PathBuf>() {
                tree_state.move_drop = Some(((*dropped_path).clone(), path.to_path_buf()));
            }
            if resp.clicked() {
                if !is_loaded {
                    toggle_expand = true;
                    if path.parent().is_some() {
                        self.pending_open_folder = Some(path.to_path_buf());
                    }
                } else if photo_count == 0 && has_subdirs {
                    toggle_expand = true;
                } else if photo_count > 0 {
                    self.open_folder_in_active_tab(path.to_path_buf(), ctx.clone());
                }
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
if ui
                        .add_enabled(
                            has_paste_file,
                            egui::Button::new((
                                self.icons.image("paste", 14.0, Color32::WHITE),
                                " Paste File",
                            )),
                        )
                        .clicked()
                    {
                        tree_state.paste_to_dir = Some(path.to_path_buf());
                        ui.close();
                    }
                ui.separator();
                if ui
                    .button((
                        self.icons.image("folder_open", 14.0, Color32::WHITE),
                        " Open Folder in Explorer",
                    ))
                    .clicked()
                {
                    super::win_shell::open_folder_in_explorer(path);
                    ui.close();
                }
                if ui.button("Open Folder in RawSuite: StarStacker").clicked() {
                    self.launch_rawsuite_starstacker(path);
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
            if !is_loaded {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    ui.label(
                        RichText::new("Loading...")
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                });
                return;
            }
            for child in subdirs {
                let child_label = child
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| child.display().to_string());
                self.render_dir_node(
                    ui,
                    ctx,
                    &child,
                    &child_label,
                    current_canon,
                    tree_state,
                );
            }
        });
        if toggle_expand {
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                is_ancestor || is_current,
            );
            state.toggle(ui);
            let now_open = state.is_open();
            state.store(ui.ctx());
            if !is_loaded && now_open {
                self.enqueue_dir_info(path, ctx);
            }
        }
    }

    pub(super) fn render_folder_tree_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let current_folder = self.tab().folder.clone();
        let current_canon = current_folder.as_deref().map(normalize_path_for_compare);
        let folders_open = self.section_open("folders", true);
        let folders_salt = ("persisted_section", "folders");
        let folders_id = ui.make_persistent_id(folders_salt);
        let mut focus_clicked = false;
        let mut expanded_this_frame = false;
        let mut loading_ancestor = false;
        let mut scrolled_to_current = false;
        egui::CollapsingHeader::new(RichText::new("Folders").strong())
            .id_salt(folders_salt)
            .default_open(folders_open)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let can_back = self.tab().folder_history.can_back();
                    let can_forward = self.tab().folder_history.can_forward();
                    let parent_dir = parent_folder_for(current_folder.as_deref());
                    if ui
                            .add_enabled(
                                can_back,
                                egui::Button::new(
                                    self.icons.image("arrow_left", 14.0, Color32::WHITE),
                                )
                                .min_size(Vec2::new(24.0, 20.0)),
                            )
                            .on_hover_text("Back to previous folder")
                            .clicked()
                        && let Some(prev) = self.tab_mut().folder_history.go_back()
                    {
                        let idx = self.active_tab_idx;
                        self.flush_tab_session(idx);
                        self.start_scan_in_tab_with_history(idx, prev, ctx.clone(), false);
                        self.activate_tab(idx);
                    }
                    if ui
                            .add_enabled(
                                can_forward,
                                egui::Button::new(
                                    self.icons.image("arrow_right", 14.0, Color32::WHITE),
                                )
                                .min_size(Vec2::new(24.0, 20.0)),
                            )
                            .on_hover_text("Forward to next folder")
                            .clicked()
                        && let Some(next) = self.tab_mut().folder_history.go_forward()
                    {
                        let idx = self.active_tab_idx;
                        self.flush_tab_session(idx);
                        self.start_scan_in_tab_with_history(idx, next, ctx.clone(), false);
                        self.activate_tab(idx);
                    }
                    if ui
                            .add_enabled(
                                parent_dir.is_some(),
                                egui::Button::new(
                                    self.icons.image("arrow_up", 14.0, Color32::WHITE),
                                )
                                .min_size(Vec2::new(24.0, 20.0)),
                            )
                            .on_hover_text("Up to parent folder")
                            .clicked()
                        && let Some(parent) = parent_dir
                    {
                        self.open_folder_in_active_tab(parent, ctx.clone());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(self.icons.image("refresh_cw", 14.0, Color32::WHITE))
                            .on_hover_text("Refresh folder tree")
                            .clicked()
                        {
                            self.dir_tree_cache.clear();
                            self.dir_tree_pending.clear();
                            self.cached_drive_roots_at = None;
                        }
                        if current_folder.is_some()
                            && ui
                                .small_button(self.icons.image("target", 14.0, Color32::WHITE))
                                .on_hover_text("Scroll to current folder")
                                .clicked()
                        {
                            focus_clicked = true;
                        }
                    });
                });
                if let Some(cur) = &current_folder {
                    let name = cur
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| cur.display().to_string());
                    let font = egui::FontId::proportional(11.5);
                    let fitted = fit_text_middle(ui.painter(), &name, &font, ui.available_width());
                    ui.label(
                        RichText::new(fitted)
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                    )
                    .on_hover_text(cur.display().to_string());
                }
                ui.separator();
                let mut tree_state = DirTreeRenderState::default();
                egui::ScrollArea::both()
                    .wheel_scroll_multiplier(Vec2::new(10.0, 10.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for root in self.cached_drive_roots(ctx) {
                            self.render_dir_node(
                                ui,
                                ctx,
                                &root.path,
                                &root.label,
                                current_canon.as_deref(),
                                &mut tree_state,
                            );
                        }
                    });
                let DirTreeRenderState {
                    move_drop,
                    paste_to_dir,
                    expanded_this_frame: tree_expanded,
                    loading_ancestor: tree_loading_ancestor,
                    scrolled_to_current: tree_scrolled,
                } = tree_state;
                expanded_this_frame = tree_expanded;
                loading_ancestor = tree_loading_ancestor;
                scrolled_to_current = tree_scrolled;
                if let Some((src, dest_dir)) = move_drop {
                    self.move_file_to_folder(&src, &dest_dir, ctx);
                }
                if let Some(dest_dir) = paste_to_dir {
                    self.paste_file_to_folder(&dest_dir, ctx);
                }
            });
        self.sync_section_state(ui.ctx(), folders_id, "folders", folders_open);
        if focus_clicked {
            self.scroll_folder_tree_to_active = true;
            ctx.request_repaint();
        } else if current_folder.is_none() || scrolled_to_current {
            self.scroll_folder_tree_to_active = false;
        } else if expanded_this_frame {
            ctx.request_repaint();
        } else if !loading_ancestor && !self.drive_roots_pending {
            self.scroll_folder_tree_to_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_drive_roots_returns_at_least_one_root() {
        let roots = mounted_drive_roots();
        assert!(!roots.is_empty());
        #[cfg(windows)]
        assert!(roots.iter().all(|r| r.path.to_string_lossy().ends_with(":\\")));
    }

    #[test]
    fn format_windows_drive_label_formats_named_and_unnamed_drives() {
        assert_eq!(format_windows_drive_label('C', Some("Windows")), "Windows (C:)");
        assert_eq!(format_windows_drive_label('D', Some("  Projects  ")), "Projects (D:)");
        assert_eq!(format_windows_drive_label('E', Some("   ")), "E:");
        assert_eq!(format_windows_drive_label('F', None), "F:");
    }

    #[test]
    fn normalize_path_for_compare_strips_verbatim_and_normalizes_case() {
        #[cfg(windows)]
        {
            assert_eq!(
                normalize_path_for_compare(Path::new(r"\\?\C:\Photos\RAW")),
                PathBuf::from(r"c:\photos\raw")
            );
            assert_eq!(
                normalize_path_for_compare(Path::new(r"\\?\UNC\Nas\Photos")),
                PathBuf::from(r"\\nas\photos")
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                normalize_path_for_compare(Path::new("/tmp/Photos")),
                PathBuf::from("/tmp/Photos")
            );
        }
    }

    #[test]
    fn folder_nav_history_back_forward_and_truncation() {
        let mut h = FolderNavHistory::with_initial(Some(PathBuf::from("C:/a")));
        assert!(!h.can_back());
        assert!(!h.can_forward());

        // Pushing the same path (even different casing on Windows) is a no-op.
        h.push(PathBuf::from("C:/a"));
        assert!(!h.can_back());

        h.push(PathBuf::from("C:/b"));
        h.push(PathBuf::from("C:/c"));
        assert!(h.can_back());
        assert!(!h.can_forward());

        assert_eq!(h.go_back(), Some(PathBuf::from("C:/b")));
        assert!(h.can_back());
        assert!(h.can_forward());

        assert_eq!(h.go_back(), Some(PathBuf::from("C:/a")));
        assert!(!h.can_back());
        assert_eq!(h.go_forward(), Some(PathBuf::from("C:/b")));

        // Navigating to a new folder after going back truncates forward history.
        h.push(PathBuf::from("C:/d"));
        assert!(!h.can_forward());
        assert_eq!(h.go_back(), Some(PathBuf::from("C:/b")));
    }

    #[test]
    fn parent_folder_for_handles_roots_and_subfolders() {
        assert_eq!(parent_folder_for(None), None);
        #[cfg(windows)]
        {
            assert_eq!(parent_folder_for(Some(Path::new(r"C:\"))), None);
            assert_eq!(
                parent_folder_for(Some(Path::new(r"C:\Photos\2026"))),
                Some(PathBuf::from(r"C:\Photos"))
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(parent_folder_for(Some(Path::new("/"))), None);
            assert_eq!(
                parent_folder_for(Some(Path::new("/photos/2026"))),
                Some(PathBuf::from("/photos"))
            );
        }
    }

    #[test]
    fn top_sibling_folders_of_image_are_subfolders_of_containing_folder() {
        let parent =
            std::env::temp_dir().join(format!("rawsuite_pick_siblings_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        // Layout:
        //   parent/
        //     ShootA/          <- containing folder of the image
        //       IMG_001.jpg
        //       ShootB/, ShootC/   <- siblings of the image (expected)
        //       PICKED/, rejected/ <- excluded: listed separately by the menu
        //       .hidden/, $trash/, not-a-folder.txt
        //     ShootD/, ShootE/ <- siblings of the containing folder (must
        //                         NOT appear: they are not siblings of the image)
        for name in ["ShootD", "ShootE", "ShootA"] {
            std::fs::create_dir_all(parent.join(name)).unwrap();
        }
        let containing = parent.join("ShootA");
        for name in [
            "ShootC", "ShootB", "PICKED", "rejected", ".hidden", "$trash",
        ] {
            std::fs::create_dir_all(containing.join(name)).unwrap();
        }
        std::fs::write(containing.join("IMG_001.jpg"), b"x").unwrap();
        std::fs::write(containing.join("not-a-folder.txt"), b"x").unwrap();

        let image = containing.join("IMG_001.jpg");
        let names = |paths: &[PathBuf]| -> Vec<String> {
            paths
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect()
        };
        assert_eq!(
            names(&top_sibling_folders_of_image(&image, 10)),
            vec!["ShootB".to_string(), "ShootC".to_string()]
        );
        assert_eq!(
            names(&top_sibling_folders_of_image(&image, 1)),
            vec!["ShootB".to_string()]
        );
        assert!(top_sibling_folders_of_image(&image, 0).is_empty());

        // An image directly in `parent` sees `parent`'s subfolders instead.
        assert_eq!(
            names(&top_sibling_folders_of_image(
                &parent.join("IMG_002.jpg"),
                10
            )),
            vec![
                "ShootA".to_string(),
                "ShootD".to_string(),
                "ShootE".to_string()
            ]
        );

        #[cfg(windows)]
        assert!(top_sibling_folders_of_image(Path::new(r"C:\"), 10).is_empty());
        #[cfg(not(windows))]
        assert!(top_sibling_folders_of_image(Path::new("/"), 10).is_empty());

        let _ = std::fs::remove_dir_all(&parent);
    }
}
