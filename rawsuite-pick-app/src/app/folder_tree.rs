use super::*;

impl RawSuitePickApp {
    pub(super) fn cached_dir_info(&mut self, dir: &Path) -> (Vec<PathBuf>, usize) {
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

    pub(super) fn render_dir_node(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        path: &Path,
        label: &str,
        current_canon: Option<&Path>,
        move_drop: &mut Option<(PathBuf, PathBuf)>,
        paste_to_dir: &mut Option<PathBuf>,
        expanded_this_frame: &mut bool,
        scrolled_to_current: &mut bool,
    ) {
        let dir_canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let is_current = current_canon == Some(dir_canon.as_path());
        let is_ancestor =
            current_canon.is_some_and(|c| c.starts_with(&dir_canon) && c != dir_canon);
        let (subdirs, photo_count) = self.cached_dir_info(path);
        let has_subdirs = !subdirs.is_empty();
        let display_label = if photo_count > 0 {
            format!("{label} ({photo_count})")
        } else {
            label.to_string()
        };
        let id = ui.make_persistent_id(("sc_dir_tree", path));
        let has_paste_file = self.has_pasteable_file();

        if subdirs.is_empty() {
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
                    *scrolled_to_current = true;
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
                    *move_drop = Some(((*dropped_path).clone(), path.to_path_buf()));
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
                        .add_enabled(has_paste_file, egui::Button::new("📋 Paste File"))
                        .clicked()
                    {
                        *paste_to_dir = Some(path.to_path_buf());
                        ui.close();
                    }
                    ui.separator();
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
            *expanded_this_frame = true;
        }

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
            if is_current && self.scroll_folder_tree_to_active {
                resp.scroll_to_me(Some(egui::Align::Center));
                *scrolled_to_current = true;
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
                *move_drop = Some(((*dropped_path).clone(), path.to_path_buf()));
            }
            if resp.clicked() {
                if photo_count == 0 && has_subdirs {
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
                    .add_enabled(has_paste_file, egui::Button::new("📋 Paste File"))
                    .clicked()
                {
                    *paste_to_dir = Some(path.to_path_buf());
                    ui.close();
                }
                ui.separator();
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
                    move_drop,
                    paste_to_dir,
                    expanded_this_frame,
                    scrolled_to_current,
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
            state.store(ui.ctx());
        }
    }

    pub(super) fn render_folder_tree_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let current_folder = self.tab().folder.clone();
        let current_canon = current_folder
            .as_ref()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        let folders_open = self.section_open("folders", true);
        let folders_salt = ("persisted_section", "folders");
        let folders_id = ui.make_persistent_id(folders_salt);
        let mut expanded_this_frame = false;
        let mut scrolled_to_current = false;
        let mut focus_clicked = false;
        egui::CollapsingHeader::new(RichText::new("Folders").strong())
            .id_salt(folders_salt)
            .default_open(folders_open)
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
                        if current_folder.is_some()
                            && ui
                                .small_button("◎")
                                .on_hover_text("Scroll to current folder")
                                .clicked()
                        {
                            focus_clicked = true;
                        }
                    });
                });
                ui.separator();
                let mut move_drop: Option<(PathBuf, PathBuf)> = None;
                let mut paste_to_dir: Option<PathBuf> = None;
                egui::ScrollArea::both()
                    .wheel_scroll_multiplier(Vec2::new(10.0, 10.0))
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
                                        &mut move_drop,
                                        &mut paste_to_dir,
                                        &mut expanded_this_frame,
                                        &mut scrolled_to_current,
                                    );
                                }
                            }
                        }
                        #[cfg(not(windows))]
                        {
                            let root = PathBuf::from("/");
                            self.render_dir_node(
                                ui,
                                ctx,
                                &root,
                                "/",
                                current_canon.as_deref(),
                                &mut move_drop,
                                &mut paste_to_dir,
                                &mut expanded_this_frame,
                                &mut scrolled_to_current,
                            );
                        }
                    });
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
        } else if expanded_this_frame {
            self.scroll_folder_tree_to_active = true;
            ctx.request_repaint();
        } else {
            self.scroll_folder_tree_to_active = false;
        }
    }
}
