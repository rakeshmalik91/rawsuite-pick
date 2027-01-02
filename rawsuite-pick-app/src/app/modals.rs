use super::*;

impl RawSuitePickApp {
    pub(super) fn render_modals(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some(modal) = &self.pending_trash_modal {
            let count = modal.targets.len();
            let title = if modal.kind == TrashBatchKind::CurrentOnly && count > 1 {
                format!("Move {count} Selected Images to Recycle Bin")
            } else {
                modal.kind.title().to_string()
            };
            let preview_names: Vec<String> = modal
                .targets
                .iter()
                .take(18)
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .collect();

            let mut confirm = false;
            let mut cancel = false;

            egui::Window::new(title)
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
                            || ctx.input(|i| {
                                i.key_pressed(egui::Key::D) || i.key_pressed(egui::Key::Enter)
                            })
                        {
                            confirm = true;
                        }
                        if ui
                            .add(egui::Button::new("Cancel [Esc]").min_size(Vec2::new(110.0, 36.0)))
                            .clicked()
                            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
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

        if let Some(launch) = &self.external_app_launch {
            let editor = launch.editor_name.clone();
            let name = launch.target_name.clone();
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
                                RichText::new("Launching external application...")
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
                self.external_app_launch = None;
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
                egui::Window::new("Moving to Recycle Bin...")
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
                        ui.add(egui::ProgressBar::new(frac).animate(true).show_percentage());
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
                            use rawsuite_pick_io::keybindings::ShortcutAction;
                            let s = &self.profile.shortcuts;
                            let rows = [
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::PrevImage),
                                        s.display_list(ShortcutAction::NextImage)
                                    ),
                                    "Previous / Next image".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::PrevImageExtend),
                                        s.display_list(ShortcutAction::NextImageExtend)
                                    ),
                                    "Extend / shrink multi-selection from the anchor thumbnail"
                                        .to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {} / {} / {}",
                                        s.display_list(ShortcutAction::JumpBack10),
                                        s.display_list(ShortcutAction::JumpForward10),
                                        s.display_list(ShortcutAction::FirstImage),
                                        s.display_list(ShortcutAction::LastImage),
                                    ),
                                    "Jump 10 images or start/end".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::SelectAll),
                                    "Select all visible images".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {} / {}",
                                        s.display_list(ShortcutAction::Pick),
                                        s.display_list(ShortcutAction::Reject),
                                        s.display_list(ShortcutAction::Unmark),
                                    ),
                                    "Flag (Pick) / Reject / Unmark".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::Unpick),
                                        s.display_list(ShortcutAction::Unreject),
                                    ),
                                    "Unpick / Unreject".to_string(),
                                ),
                                (
                                    format!(
                                        "{}..{} / {}",
                                        s.display_list(ShortcutAction::Rate1),
                                        s.display_list(ShortcutAction::Rate5),
                                        s.display_list(ShortcutAction::Rate0),
                                    ),
                                    "Set 1–5 star rating / Clear rating".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::TrashCurrent),
                                    "Move current image to Recycle Bin".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::TrashRejected),
                                    "Move all Rejected to Recycle Bin".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::TrashPicked),
                                    "Move all Flagged to Recycle Bin".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::TrashUnmarked),
                                    "Move all Unmarked to Recycle Bin".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {} / {} / {}",
                                        s.display_list(ShortcutAction::ViewLoupe),
                                        s.display_list(ShortcutAction::ViewGrid),
                                        s.display_list(ShortcutAction::ViewCompare),
                                        s.display_list(ShortcutAction::ViewMultiCompare),
                                    ),
                                    "Loupe / Grid / 2-Up / Multi-Compare (up to 5)".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::PinCompare),
                                        s.display_list(ShortcutAction::PinMultiCompare),
                                    ),
                                    "Pin current photo to 2-Up / Multi-Compare".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / Double-click / {}",
                                        s.display_list(ShortcutAction::ToggleZoom),
                                        s.display_list(ShortcutAction::FitScreen),
                                    ),
                                    "Toggle 1:1 (100%) zoom / Fit screen".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::ToggleFullRaw),
                                    "Toggle Full RAW sensor demosaicing".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::ToggleFocusPeaking),
                                        s.display_list(ShortcutAction::ToggleClipping),
                                    ),
                                    "Toggle GPU Focus Peaking / Clip Warning".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {} / {}",
                                        s.display_list(ShortcutAction::ToggleInspector),
                                        s.display_list(ShortcutAction::ToggleFilmstrip),
                                        s.display_list(ShortcutAction::ToggleAutoAdvance),
                                    ),
                                    "Toggle Inspector / Filmstrip / Auto-Advance".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / Esc",
                                        s.display_list(ShortcutAction::ToggleFullscreen)
                                    ),
                                    "Toggle Fullscreen / Exit Fullscreen".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::RefreshFolder),
                                    "Refresh active folder".to_string(),
                                ),
                                (
                                    "Swipe Left / Right".to_string(),
                                    "Next / Previous image (when Fit)".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {} / {}",
                                        s.display_list(ShortcutAction::OpenFolder),
                                        s.display_list(ShortcutAction::NewTab),
                                        s.display_list(ShortcutAction::CloseTab),
                                    ),
                                    "Open in tab / New tab / Close tab".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::CopyFile),
                                        s.display_list(ShortcutAction::PasteFile),
                                    ),
                                    "Copy / Paste active file".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::Export),
                                    "Toggle Export modal".to_string(),
                                ),
                                (
                                    format!(
                                        "{} / {}",
                                        s.display_list(ShortcutAction::OpenInDevelop),
                                        s.display_list(ShortcutAction::OpenSettings),
                                    ),
                                    "Edit in RawSuite: Develop / Settings".to_string(),
                                ),
                                (
                                    s.display_list(ShortcutAction::ToggleHelp),
                                    "Toggle Keyboard Shortcuts".to_string(),
                                ),
                            ];
                            for (k, d) in rows {
                                ui.label(RichText::new(k).monospace().strong());
                                ui.label(d);
                                ui.end_row();
                            }
                        });
                });
            if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)) {
                open = false;
            }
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
                            RichText::new(
                                "Co-authored by Gemini 4 Hydrogen, Meta Muse Ember 1.1 & GitHub Copilot Fusion",
                            )
                            .size(12.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!(
                                "v{} · {}",
                                option_env!("RAWSUITE_BUILD_VERSION")
                                    .unwrap_or(env!("CARGO_PKG_VERSION")),
                                self.gpu_summary
                            ))
                            .size(11.0)
                            .weak(),
                        );
                    });
                });
            if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)) {
                open = false;
            }
            self.show_about_modal = open;
        }

        if self.show_preferences_modal {
            let mut open = self.show_preferences_modal;
            let pref_size = Vec2::new(880.0, 580.0);
            egui::Window::new("Settings")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .movable(true)
                .default_pos(ctx.content_rect().center() - pref_size * 0.5)
                .default_size(pref_size)
                .min_size(Vec2::new(680.0, 420.0))
                .max_width((ctx.content_rect().width() - 32.0).max(680.0))
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(720.0, 460.0));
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
                                (PrefsTab::Workspace, "Workspace"),
                                (PrefsTab::FullscreenControls, "Fullscreen Controls"),
                                (PrefsTab::ExternalEditors, "External Editors"),
                                (PrefsTab::Shortcuts, "Shortcuts"),
                                (PrefsTab::FileAssociations, "File Associations"),
                                (PrefsTab::Cache, "Cache"),
                                (PrefsTab::Updates, "Updates"),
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
                                        ui.set_max_width((right_w - 16.0).max(400.0));
                                        match self.prefs_tab {
                                PrefsTab::ExternalEditors => {
                                    ui.label(RichText::new("External Editors").strong().size(18.0));
                                    ui.label(
                                        RichText::new("Configure external RAW editors, StarStacker, and double-click launch behavior.")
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
                                                    RichText::new("Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("Not found")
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
                                                    .desired_width((ui.available_width() - 200.0).max(140.0)),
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
                                            if ui.button("Browse...").clicked()
                                                && let Some(file) = rfd::FileDialog::new().pick_file() {
                                                    self.rawsuite_develop_path_buf =
                                                        file.to_string_lossy().to_string();
                                                    self.profile.rawsuite_develop_path = Some(file);
                                                    self.profile_dirty = true;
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
                                            ui.label(RichText::new("RawSuite - StarStacker").strong().size(13.5));
                                            let valid = self
                                                .profile
                                                .rawsuite_starstacker_path
                                                .as_ref()
                                                .is_some_and(|p| p.is_file());
                                            if valid {
                                                ui.label(
                                                    RichText::new("Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("Not found")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(251, 191, 36)),
                                                );
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let edit = ui.add(
                                                egui::TextEdit::singleline(&mut self.rawsuite_starstacker_path_buf)
                                                    .hint_text("Path to rawsuite-starstacker executable...")
                                                    .desired_width((ui.available_width() - 200.0).max(140.0)),
                                            );
                                            if edit.changed() {
                                                let trimmed = self.rawsuite_starstacker_path_buf.trim();
                                                self.profile.rawsuite_starstacker_path = if trimmed.is_empty() {
                                                    None
                                                } else {
                                                    Some(PathBuf::from(trimmed))
                                                };
                                                self.profile_dirty = true;
                                            }
                                            if ui.button("Browse...").clicked()
                                                && let Some(file) = rfd::FileDialog::new().pick_file() {
                                                    self.rawsuite_starstacker_path_buf =
                                                        file.to_string_lossy().to_string();
                                                    self.profile.rawsuite_starstacker_path = Some(file);
                                                    self.profile_dirty = true;
                                                }
                                            if ui.button("Auto-Detect").clicked() {
                                                if let Some(found) = autodetect_rawsuite_starstacker_path() {
                                                    self.rawsuite_starstacker_path_buf =
                                                        found.to_string_lossy().to_string();
                                                    self.profile.rawsuite_starstacker_path = Some(found);
                                                    self.profile_dirty = true;
                                                    self.set_toast(
                                                        "Detected RawSuite - StarStacker executable.",
                                                        false,
                                                    );
                                                } else {
                                                    self.set_toast(
                                                        "Could not auto-detect RawSuite - StarStacker.",
                                                        true,
                                                    );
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
                                                    RichText::new("Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("Not found")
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
                                                    .desired_width((ui.available_width() - 200.0).max(140.0)),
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
                                            if ui.button("Browse...").clicked()
                                                && let Some(file) = rfd::FileDialog::new().pick_file() {
                                                    self.lightroom_path_buf =
                                                        file.to_string_lossy().to_string();
                                                    self.profile.lightroom_path = Some(file);
                                                    self.profile_dirty = true;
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
                                            ui.label(RichText::new("GIMP").strong().size(13.5));
                                            let gimp_valid = self
                                                .profile
                                                .gimp_path
                                                .as_ref()
                                                .is_some_and(|p| p.is_file());
                                            if gimp_valid {
                                                ui.label(
                                                    RichText::new("Connected")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(52, 211, 153)),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("Not found")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(251, 191, 36)),
                                                );
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let edit = ui.add(
                                                egui::TextEdit::singleline(&mut self.gimp_path_buf)
                                                    .hint_text("Path to GIMP executable...")
                                                    .desired_width((ui.available_width() - 200.0).max(140.0)),
                                            );
                                            if edit.changed() {
                                                let trimmed = self.gimp_path_buf.trim();
                                                self.profile.gimp_path = if trimmed.is_empty() {
                                                    None
                                                } else {
                                                    Some(PathBuf::from(trimmed))
                                                };
                                                self.profile_dirty = true;
                                            }
                                            if ui.button("Browse...").clicked()
                                                && let Some(file) = rfd::FileDialog::new().pick_file()
                                            {
                                                self.gimp_path_buf =
                                                    file.to_string_lossy().to_string();
                                                self.profile.gimp_path = Some(file);
                                                self.profile_dirty = true;
                                            }
                                            if ui.button("Auto-Detect").clicked() {
                                                if let Some(found) = autodetect_gimp_path() {
                                                    self.gimp_path_buf =
                                                        found.to_string_lossy().to_string();
                                                    self.profile.gimp_path = Some(found);
                                                    self.profile_dirty = true;
                                                    self.set_toast("Detected GIMP executable.", false);
                                                } else {
                                                    self.set_toast("Could not auto-detect GIMP.", true);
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
                                                        ThumbDoubleClickTarget::Gimp => "GIMP",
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
                                                            ThumbDoubleClickTarget::Gimp,
                                                            "GIMP",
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
                                            self.profile.shortcuts.tooltip(
                                                "Auto-advance to next photo after flagging or rating",
                                                rawsuite_pick_io::keybindings::ShortcutAction::ToggleAutoAdvance,
                                            ),
                                        );
                                        ui.label(
                                            RichText::new("Automatically moves selection to the next image after Pick (P), Reject (X), Unmark (U), or Star Rating (1–5).")
                                                .size(11.5)
                                                .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                        ui.add_space(6.0);
                                        if ui
                                            .checkbox(
                                                &mut self.store_culling_data_in_working_folder,
                                                "Keep culling data in working folder (.rawsuite-pick.json)",
                                            )
                                            .changed()
                                        {
                                            self.flush_all_sessions();
                                        }
                                        ui.label(
                                            RichText::new("Stores flags, star ratings, and trash history inside the photo folder (deleted automatically if no culling data exists). When disabled, stores sessions in AppData.")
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
                                        self.profile.shortcuts.tooltip(
                                            "Auto-advance after flagging or rating",
                                            rawsuite_pick_io::keybindings::ShortcutAction::ToggleAutoAdvance,
                                        ),
                                    );
                                    ui.checkbox(
                                        &mut self.show_focus_point,
                                        "Show camera AF focus point box",
                                    );
                                    ui.checkbox(
                                        &mut self.subject_tracking_zoom,
                                        "Subject-tracking zoom on double-click & navigation",
                                    );
                                    ui.checkbox(
                                        &mut self.swipe_navigation_enabled,
                                        "Swipe to navigate between photos",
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
                                    let prev_raw_mode = self.profile.raw_view_mode;
                                    let mut next_raw_mode = prev_raw_mode;
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            self.profile.shortcuts.tooltip(
                                                "RAW navigating mode",
                                                rawsuite_pick_io::keybindings::ShortcutAction::ToggleFullRaw,
                                            ),
                                        );
                                        egui::ComboBox::from_id_salt("settings_raw_view_mode_combo")
                                            .selected_text(next_raw_mode.label())
                                            .show_ui(ui, |ui| {
                                                for &mode in rawsuite_pick_io::persistence::RawViewMode::ALL {
                                                    ui.selectable_value(
                                                        &mut next_raw_mode,
                                                        mode,
                                                        mode.label(),
                                                    );
                                                }
                                            });
                                    });
                                    if next_raw_mode != prev_raw_mode {
                                        self.set_raw_view_mode(next_raw_mode);
                                    }
                                    let prev_zoom_mode = self.profile.raw_zoom_mode;
                                    let mut next_zoom_mode = prev_zoom_mode;
                                    ui.horizontal(|ui| {
                                        ui.label("RAW on zoom mode");
                                        egui::ComboBox::from_id_salt("settings_raw_zoom_mode_combo")
                                            .selected_text(next_zoom_mode.label())
                                            .show_ui(ui, |ui| {
                                                for &mode in rawsuite_pick_io::persistence::RawZoomMode::ALL {
                                                    ui.selectable_value(
                                                        &mut next_zoom_mode,
                                                        mode,
                                                        mode.label(),
                                                    );
                                                }
                                            });
                                    });
                                    if next_zoom_mode != prev_zoom_mode {
                                        self.set_raw_zoom_mode(next_zoom_mode);
                                    }
                                    ui.add_space(6.0);
                                    let mut opacity_pct =
                                        (self.profile.fullscreen_panel_opacity.clamp(0.2, 1.0)
                                            * 100.0)
                                            .round();
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Slider::new(
                                                    &mut opacity_pct,
                                                    20.0..=100.0,
                                                )
                                                .step_by(5.0)
                                                .suffix("%")
                                                .text("Fullscreen floating panel opacity"),
                                            )
                                            .changed()
                                        {
                                            self.profile.fullscreen_panel_opacity =
                                                (opacity_pct / 100.0).clamp(0.2, 1.0);
                                            self.profile_dirty = true;
                                        }
                                        if (self.profile.fullscreen_panel_opacity
                                            - rawsuite_pick_io::persistence::DEFAULT_FULLSCREEN_PANEL_OPACITY)
                                            .abs()
                                            > 0.005
                                            && ui.small_button("Reset").clicked()
                                        {
                                            self.profile.fullscreen_panel_opacity =
                                                rawsuite_pick_io::persistence::DEFAULT_FULLSCREEN_PANEL_OPACITY;
                                            self.profile_dirty = true;
                                        }
                                    });
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Local Network Fullscreen Share")
                                            .strong()
                                            .size(13.0),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Share a live fullscreen touch view to iPad or tablet browsers on your local network (same port 7878 as RawSuite: Develop).",
                                        )
                                        .size(11.5)
                                        .weak(),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if self.lan_share.is_some() {
                                            if ui.button("Stop Sharing").clicked() {
                                                self.lan_share = None;
                                                self.lan_share_renderer = None;
                                                self.lan_share_status = "Stopped.".to_string();
                                            }
                                            if let Some(server) = &self.lan_share {
                                                let url = server.url();
                                                ui.monospace(&url);
                                                if ui.button("Copy URL").clicked() {
                                                    ctx.copy_text(url.clone());
                                                    self.lan_share_status = format!("Copied {url}");
                                                }
                                            }
                                        } else if ui.button("Start Local Share").clicked() {
                                            match super::lan_share::LanShareServer::start(
                                                super::lan_share::DEFAULT_LAN_PORT,
                                            ) {
                                                Ok(server) => {
                                                    self.lan_share_status =
                                                        format!("Sharing at {}", server.url());
                                                    self.lan_share = Some(server);
                                                    self.lan_share_dirty = true;
                                                }
                                                Err(err) => {
                                                    self.lan_share_status = err;
                                                }
                                            }
                                        }
                                    });
                                    if !self.lan_share_status.is_empty() {
                                        ui.label(
                                            RichText::new(&self.lan_share_status)
                                                .size(11.0)
                                                .weak(),
                                        );
                                    }
                                    ui.add_space(10.0);
                                    ui.label(RichText::new("Visible Panels").strong().size(13.0));
                                    ui.add_space(4.0);
                                    ui.checkbox(&mut self.show_tab_bar, "Tab bar");
                                    ui.checkbox(&mut self.show_top_toolbar, "Toolbar");
                                    ui.checkbox(&mut self.show_action_dock, "Action dock");
                                    ui.checkbox(&mut self.show_folder_tree, "Folders tree");
                                    ui.checkbox(
                                        &mut self.show_filmstrip,
                                        self.profile.shortcuts.tooltip(
                                            "Filmstrip",
                                            rawsuite_pick_io::keybindings::ShortcutAction::ToggleFilmstrip,
                                        ),
                                    );
                                    ui.checkbox(
                                        &mut self.show_inspector,
                                        self.profile.shortcuts.tooltip(
                                            "Inspector",
                                            rawsuite_pick_io::keybindings::ShortcutAction::ToggleInspector,
                                        ),
                                    );
                                }
                                PrefsTab::FullscreenControls => {
                                    ui.label(
                                        RichText::new("Fullscreen Controls")
                                            .strong()
                                            .size(18.0),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Choose the layout and visible buttons for the floating Controls panel in fullscreen mode.",
                                        )
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.add_space(12.0);
                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(RichText::new("Shape").strong());
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            use rawsuite_pick_io::persistence::FullscreenControlsShape;
                                            if ui
                                                .radio_value(
                                                    &mut self.profile.fullscreen_controls.shape,
                                                    FullscreenControlsShape::Horizontal,
                                                    "Horizontal list",
                                                )
                                                .changed()
                                            {
                                                self.profile_dirty = true;
                                            }
                                            if ui
                                                .radio_value(
                                                    &mut self.profile.fullscreen_controls.shape,
                                                    FullscreenControlsShape::Circular,
                                                    "Circular",
                                                )
                                                .changed()
                                            {
                                                self.profile_dirty = true;
                                            }
                                        });
                                    });
                                    ui.add_space(10.0);
                                    card_frame().show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("Buttons").strong());
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.button("Reset to Defaults").clicked() {
                                                        self.profile.fullscreen_controls =
                                                            rawsuite_pick_io::persistence::FullscreenControlsConfig::default();
                                                        self.profile_dirty = true;
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(6.0);
                                        let mut selected =
                                            self.profile.fullscreen_controls.buttons.clone();
                                        let mut list_changed = false;
                                        egui::Grid::new("pick_fullscreen_controls_buttons_grid")
                                            .num_columns(3)
                                            .spacing([18.0, 6.0])
                                            .show(ui, |ui| {
                                                for (i, &btn) in rawsuite_pick_io::persistence::FullscreenControlButton::ALL
                                                    .iter()
                                                    .enumerate()
                                                {
                                                    let mut is_on = selected.contains(&btn);
                                                    if ui
                                                        .checkbox(&mut is_on, btn.label())
                                                        .changed()
                                                    {
                                                        if is_on && !selected.contains(&btn) {
                                                            selected.push(btn);
                                                            list_changed = true;
                                                        } else if !is_on {
                                                            selected.retain(|&b| b != btn);
                                                            list_changed = true;
                                                        }
                                                    }
                                                    if (i + 1) % 3 == 0 {
                                                        ui.end_row();
                                                    }
                                                }
                                            });
                                        if list_changed {
                                            self.profile.fullscreen_controls.buttons = selected;
                                            self.profile_dirty = true;
                                        }
                                    });
                                }
                                PrefsTab::Shortcuts => {
                                    if shortcuts_ui::render_shortcuts_tab(
                                        ui,
                                        &mut self.profile.shortcuts,
                                        &mut self.shortcut_settings,
                                    ) {
                                        self.profile_dirty = true;
                                    }
                                }
                                PrefsTab::FileAssociations => {
                                    ui.label(
                                        RichText::new("File Associations")
                                            .strong()
                                            .size(18.0),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Configure Windows Explorer integration and default file-type handlers.",
                                        )
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.add_space(12.0);
                                    ui.label(
                                        RichText::new("Windows Explorer Integration")
                                            .strong()
                                            .size(13.0),
                                    );
                                    ui.add_space(4.0);
                                    let mut ctx_menu_enabled = *self
                                        .explorer_context_menu_enabled
                                        .get_or_insert_with(
                                            win_shell::is_folder_context_menu_registered,
                                        );
                                    if ui
                                        .checkbox(
                                            &mut ctx_menu_enabled,
                                            "Add \"Open with RawSuite Pick\" to folder context menu",
                                        )
                                        .on_hover_text(
                                            "Registers a Windows Explorer right-click entry on folders (current user, no admin required).",
                                        )
                                        .changed()
                                    {
                                        match win_shell::set_folder_context_menu_registered(
                                            ctx_menu_enabled,
                                        ) {
                                            Ok(()) => {
                                                self.explorer_context_menu_enabled =
                                                    Some(ctx_menu_enabled);
                                                let msg = if ctx_menu_enabled {
                                                    "Added \"Open with RawSuite Pick\" to folder context menu."
                                                } else {
                                                    "Removed \"Open with RawSuite Pick\" from folder context menu."
                                                };
                                                self.set_toast(msg, false);
                                            }
                                            Err(err) => {
                                                self.set_toast(err, true);
                                            }
                                        }
                                    }
                                    ui.add_space(10.0);
                                    ui.label(RichText::new("File Types").strong().size(13.0));
                                    ui.label(
                                        RichText::new(
                                            "Checked types register RawSuite: Pick in Windows (Open With, Default Apps, and \"View in RawSuite: Pick\" under Show more options in Windows 11 Explorer). Windows prevents apps from overriding existing defaults — use Open Windows Default Apps (or Open with -> Always) if another app still opens a type.",
                                        )
                                        .size(11.5)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    let selected_before = self.effective_associated_exts();
                                    let mut selected = selected_before.clone();
                                    egui::ScrollArea::vertical()
                                        .max_height(360.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            for &(group_name, exts) in
                                                win_shell::FILE_TYPE_GROUPS
                                            {
                                                let mut group_checked = exts
                                                    .iter()
                                                    .all(|ext| selected.iter().any(|e| e == ext));
                                                if ui
                                                    .checkbox(&mut group_checked, group_name)
                                                    .changed()
                                                {
                                                    if group_checked {
                                                        for ext in exts {
                                                            if !selected.iter().any(|e| e == ext) {
                                                                selected.push((*ext).to_string());
                                                            }
                                                        }
                                                    } else {
                                                        selected
                                                            .retain(|e| !exts.contains(&e.as_str()));
                                                    }
                                                }
                                                ui.horizontal_wrapped(|ui| {
                                                    for ext in exts {
                                                        let mut checked =
                                                            selected.iter().any(|e| e == ext);
                                                        if ui.checkbox(&mut checked, *ext).changed()
                                                        {
                                                            if checked
                                                                && !selected
                                                                    .iter()
                                                                    .any(|e| e == ext)
                                                            {
                                                                selected.push((*ext).to_string());
                                                            }
                                                            if !checked {
                                                                selected.retain(|e| e != ext);
                                                            }
                                                        }
                                                    }
                                                });
                                            }
                                        });
                                    ui.add_space(6.0);
                                    let mut apply_clicked = false;
                                    ui.horizontal(|ui| {
                                        apply_clicked = ui
                                            .button("Apply to Windows")
                                            .on_hover_text(
                                                "Re-write the checked file-type associations and context-menu entries to Windows.",
                                            )
                                            .clicked();
                                        if ui
                                            .button("Open Windows Default Apps")
                                            .on_hover_text(
                                                "Open Windows Settings -> Default Apps to assign RawSuite: Pick for extensions already claimed by another app.",
                                            )
                                            .clicked()
                                            && let Err(err) = win_shell::open_windows_default_apps()
                                        {
                                            self.set_toast(err, true);
                                        }
                                    });
                                    if selected != selected_before || apply_clicked {
                                        let ordered: Vec<String> = win_shell::all_supported_exts()
                                            .into_iter()
                                            .filter(|ext| selected.iter().any(|e| e == ext))
                                            .map(|ext| ext.to_string())
                                            .collect();
                                        self.apply_associated_exts(ordered);
                                        if apply_clicked {
                                            self.set_toast(
                                                "Registered checked types with Windows. Use Default Apps if another app still owns an extension.",
                                                false,
                                            );
                                        }
                                    }
                                }
                                PrefsTab::Cache => {
                                    ui.label(RichText::new("Cache Cleanup").strong().size(18.0));
                                    ui.label(
                                        RichText::new(
                                            "Pick manages disposable disk thumbnails and app-managed AI grouping results here. Folder-local AI sidecars and culling/session data are never removed.",
                                        )
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.add_space(12.0);
                                    let mut limits_changed = false;
                                    limits_changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut self.profile.cache_max_age_days,
                                                1..=365,
                                            )
                                            .text("Maximum cache age (days)"),
                                        )
                                        .changed();
                                    limits_changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut self.profile.cache_max_size_mb,
                                                256..=16_384,
                                            )
                                            .text("Combined cache size (MiB)"),
                                        )
                                        .changed();
                                    if limits_changed {
                                        self.profile_dirty = true;
                                        if let Err(error) = self.cache_cleanup_tx.send(
                                            super::cache_maintenance::Command::SettingsChanged(
                                                super::cache_maintenance::CacheSettings::new(
                                                    self.profile.cache_max_age_days,
                                                    self.profile.cache_max_size_mb,
                                                ),
                                            ),
                                        ) {
                                            self.set_toast(
                                                format!("Could not update cache cleanup: {error}"),
                                                true,
                                            );
                                        }
                                    }
                                    ui.add_space(6.0);
                                    if ui.button("Clean Now").clicked()
                                        && let Err(error) = self
                                            .cache_cleanup_tx
                                            .send(super::cache_maintenance::Command::CleanNow)
                                    {
                                        self.set_toast(
                                            format!("Could not start cache cleanup: {error}"),
                                            true,
                                        );
                                    }
                                    ui.add_space(8.0);
                                    for (label, path) in [
                                        ("Thumbnail cache", &self.app_paths.thumb_cache_dir),
                                        ("AI grouping cache (*.ai.json)", &self.app_paths.sessions_dir),
                                    ] {
                                        ui.label(
                                            RichText::new(format!("{label}: {}", path.display()))
                                                .size(11.5)
                                                .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                    }
                                }
                                PrefsTab::Updates => {
                                    ui.label(RichText::new("Software Updates").strong().size(18.0));
                                    ui.label(
                                        RichText::new(
                                            "Check for new RawSuite: Pick releases and install updates.",
                                        )
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.add_space(12.0);
                                    ui.checkbox(
                                        &mut self.auto_check_updates,
                                        "Automatically check for updates at startup",
                                    )
                                    .on_hover_text(
                                        "Checks GitHub Releases at most once a day and notifies you when a newer version is available. Downloads only happen when you click below.",
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                !self.update_busy,
                                                egui::Button::new("Check for updates now"),
                                            )
                                            .clicked()
                                        {
                                            self.start_update_check(Some(ui.ctx().clone()));
                                        }
                                        if self.update_available.is_some()
                                            && ui
                                                .add_enabled(
                                                    !self.update_busy,
                                                    egui::Button::new("Download & install update"),
                                                )
                                                .clicked()
                                        {
                                            self.start_update_download(Some(ui.ctx().clone()));
                                        }
                                    });
                                    if !self.update_status.is_empty() {
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(&self.update_status)
                                                .size(11.5)
                                                .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                    }
                                }
                                        }
                                    });
                            },
                        );
                    });
                });
            self.show_preferences_modal = open;
        }

        if self.show_export_modal {
            let mut open = self.show_export_modal;
            let mut cancel_clicked = false;
            let mut trigger_export: Option<(ExportFormat, Vec<(PathBuf, PathBuf)>)> = None;
            let selected_count = self.tab().selected_entries_in_order().len();
            let modal_title = if selected_count > 1 {
                format!("Export Images ({selected_count} selected)")
            } else {
                "Export Image".to_string()
            };
            let modal_size = Vec2::new(560.0, 420.0);
            egui::Window::new(modal_title)
                .id(egui::Id::unique("rawsuite_pick_export_modal"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .movable(true)
                .default_pos(ctx.content_rect().center() - modal_size * 0.5)
                .default_size(modal_size)
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(520.0, 360.0));
                    let card = || {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(20, 26, 38))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(45, 58, 82)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(12, 8))
                    };

                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("File Format").strong().size(13.0));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.export_settings.format_kind,
                                ExportFormatKind::Jpeg,
                                "JPEG",
                            );
                            ui.selectable_value(
                                &mut self.export_settings.format_kind,
                                ExportFormatKind::Png,
                                "PNG",
                            );
                            ui.selectable_value(
                                &mut self.export_settings.format_kind,
                                ExportFormatKind::Tiff16,
                                "TIFF (16-bit)",
                            );
                        });
                        ui.add_space(6.0);
                        match self.export_settings.format_kind {
                            ExportFormatKind::Jpeg => {
                                let mut q = self.export_settings.jpeg_quality as u32;
                                ui.add(egui::Slider::new(&mut q, 50..=100).text("JPEG Quality"));
                                self.export_settings.jpeg_quality = q as u8;
                            }
                            ExportFormatKind::Png => {
                                ui.label(
                                    RichText::new("Lossless 8-bit sRGB PNG.")
                                        .size(11.5)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                            ExportFormatKind::Tiff16 => {
                                ui.label(
                                    RichText::new("Lossless 16-bit per channel TIFF for archival & external finishing.")
                                        .size(11.5)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                        }
                    });

                    ui.add_space(8.0);
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("Destination & Naming").strong().size(13.0));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.export_settings.target_mode,
                                ExportTargetDirMode::SourceFolder,
                                "Source Folder",
                            );
                            ui.selectable_value(
                                &mut self.export_settings.target_mode,
                                ExportTargetDirMode::Subfolder,
                                "Subfolder",
                            );
                            ui.selectable_value(
                                &mut self.export_settings.target_mode,
                                ExportTargetDirMode::SpecificFolder,
                                "Specific Folder",
                            );
                        });
                        ui.add_space(6.0);
                        match self.export_settings.target_mode {
                            ExportTargetDirMode::SourceFolder => {}
                            ExportTargetDirMode::Subfolder => {
                                ui.horizontal(|ui| {
                                    ui.label("Subfolder:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.export_settings.subfolder_template,
                                        )
                                        .hint_text("Exports or {date}")
                                        .desired_width(260.0),
                                    );
                                });
                            }
                            ExportTargetDirMode::SpecificFolder => {
                                ui.horizontal(|ui| {
                                    ui.label("Folder:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.export_settings.specific_dir,
                                        )
                                        .hint_text("Choose target directory...")
                                        .desired_width(290.0),
                                    );
                                    if ui.button("Browse...").clicked()
                                        && let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                            self.export_settings.specific_dir =
                                                dir.to_string_lossy().to_string();
                                        }
                                });
                            }
                        }

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Filename:");
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.export_settings.filename_template,
                                )
                                .hint_text("{name}")
                                .desired_width(260.0),
                            );
                        });
                        ui.label(
                            RichText::new(
                                "Variables: {name} {date} {year} {month} {day} {camera} {iso} {folder}",
                            )
                            .size(10.5)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                    });

                    ui.add_space(8.0);
                    let export_entries: Vec<_> = self
                        .tab()
                        .selected_entries_in_order()
                        .into_iter()
                        .map(|e| (e.path.clone(), e.exif.clone()))
                        .collect();
                    if let Some((first_path, first_exif)) = export_entries.first() {
                        let first_resolved = resolve_export_path(
                            first_path,
                            first_exif,
                            &self.export_settings,
                        );
                        let output_label = if export_entries.len() > 1 {
                            format!(
                                "Output ({} files, first): {}",
                                export_entries.len(),
                                first_resolved.display()
                            )
                        } else {
                            format!("Output: {}", first_resolved.display())
                        };
                        ui.label(
                            RichText::new(output_label)
                                .size(11.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(8.0);
                        let can_export = !export_entries.is_empty();
                        let btn_text = if export_entries.len() > 1 {
                            format!("Export ({})", export_entries.len())
                        } else {
                            "Export".to_string()
                        };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let enter_pressed =
                                can_export && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                            if ui
                                .add_enabled_ui(can_export, |ui| {
                                    ui.add_sized(
                                        Vec2::new(110.0, 28.0),
                                        egui::Button::new(RichText::new(btn_text).strong()),
                                    )
                                })
                                .inner
                                .clicked()
                                || enter_pressed
                            {
                                let jobs = export_entries
                                    .iter()
                                    .map(|(p, exif)| {
                                        (p.clone(), resolve_export_path(p, exif, &self.export_settings))
                                    })
                                    .collect();
                                trigger_export =
                                    Some((self.export_settings.active_format(), jobs));
                            }
                            if ui
                                .add_sized(Vec2::new(90.0, 28.0), egui::Button::new("Cancel"))
                                .clicked()
                            {
                                cancel_clicked = true;
                            }
                        });
                    } else {
                        ui.label(
                            RichText::new("No image selected.")
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                    }
                });
            if cancel_clicked || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                open = false;
            }
            self.show_export_modal = open;
            if let Some((fmt, jobs)) = trigger_export
                && self.export_entries_parallel(ctx, fmt, jobs)
            {
                self.show_export_modal = false;
            }
        }
    }
}
