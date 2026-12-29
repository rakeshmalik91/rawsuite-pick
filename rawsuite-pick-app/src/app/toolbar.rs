use super::*;

impl RawSuitePickApp {
    pub(super) fn render_splash_overlay(&mut self, ui: &mut egui::Ui) {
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

                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(card_rect.shrink(26.0)),
                    |ui| {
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
                    },
                );
            });
    }

    pub(super) fn render_tab_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                let label = (
                    self.icons.image(
                        "folder",
                        14.0,
                        if is_active {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(148, 163, 184)
                        },
                    ),
                    format!(" {} ({count_label})", tab.title),
                );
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

                let frame_resp = egui::Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(1.0, stroke_col))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tab_resp = ui.selectable_label(is_active, label);
                            if tab_resp.clicked() {
                                activate_req = Some(idx);
                            }
                            if tab_resp.middle_clicked() && self.tabs.len() > 1 {
                                close_req = Some(idx);
                            }
                            if self.tabs.len() > 1
                                && ui
                                    .add(
                                        egui::Button::new(
                                            self.icons.image("x", 11.0, Color32::from_rgb(148, 163, 184)),
                                        )
                                        .min_size(Vec2::new(22.0, 18.0))
                                        .corner_radius(CornerRadius::same(4)),
                                    )
                                    .on_hover_text(self.profile.shortcuts.tooltip(
                                        "Close tab",
                                        rawsuite_pick_io::keybindings::ShortcutAction::CloseTab,
                                    ))
                                    .clicked()
                            {
                                close_req = Some(idx);
                            }
                        });
                    });
                if frame_resp.response.middle_clicked() && self.tabs.len() > 1 {
                    close_req = Some(idx);
                }
            }

            if ui
                .add(
                    egui::Button::new((
                        self.icons.image("plus", 12.0, Color32::from_rgb(148, 163, 184)),
                        RichText::new(" Tab"),
                    ))
                    .min_size(Vec2::new(52.0, 20.0))
                    .corner_radius(CornerRadius::same(4)),
                )
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "Open folder in new tab",
                    rawsuite_pick_io::keybindings::ShortcutAction::NewTab,
                ))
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
        if add_tab_req
            && let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_tab(folder, true, ctx.clone());
            }
    }

    pub(super) fn render_top_toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                .button(self.icons.image("folder_open", 18.0, Color32::WHITE))
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "Open folder in active tab",
                    rawsuite_pick_io::keybindings::ShortcutAction::OpenFolder,
                ))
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

            if ui
                .selectable_label(
                    self.view_mode == ViewMode::Loupe,
                    self.icons.image("loupe", 18.0, Color32::WHITE),
                )
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "Loupe view",
                    rawsuite_pick_io::keybindings::ShortcutAction::ViewLoupe,
                ))
                .clicked()
            {
                self.view_mode = ViewMode::Loupe;
            }
            if ui
                .selectable_label(
                    self.view_mode == ViewMode::Grid,
                    self.icons.image("grid", 18.0, Color32::WHITE),
                )
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "Grid view",
                    rawsuite_pick_io::keybindings::ShortcutAction::ViewGrid,
                ))
                .clicked()
            {
                self.view_mode = ViewMode::Grid;
            }
            if ui
                .selectable_label(
                    self.view_mode == ViewMode::Compare,
                    self.icons.image("compare", 18.0, Color32::WHITE),
                )
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "2-Up Compare view",
                    rawsuite_pick_io::keybindings::ShortcutAction::ViewCompare,
                ))
                .clicked()
                && self.pinned_compare_path.is_none()
                && let Some(sel) = self.tab().selected_entry().cloned()
            {
                self.view_mode = ViewMode::Compare;
                self.pin_compare_image(sel.path, sel.exif.focus_point);
            }
            if ui
                .selectable_label(
                    self.view_mode == ViewMode::MultiCompare,
                    self.icons.image("multi_compare", 18.0, Color32::WHITE),
                )
                .on_hover_text(self.profile.shortcuts.tooltip(
                    "Multi-Slider Compare view (up to 5)",
                    rawsuite_pick_io::keybindings::ShortcutAction::ViewMultiCompare,
                ))
                .clicked()
                && !self.open_multi_compare_from_selection()
            {
                if self.multi_compare_pins.is_empty()
                    && let Some(sel) = self.tab().selected_entry().cloned()
                {
                    self.add_multi_compare_pin(sel.path, sel.exif.focus_point);
                }
                self.view_mode = ViewMode::MultiCompare;
            }

            ui.separator();

            {
                let all_icon = self.icons.image("folder", 14.0, Color32::from_rgb(148, 163, 184));
                let picked_icon =
                    self.icons.image("check", 14.0, Color32::from_rgb(52, 211, 153));
                let unmarked_icon =
                    self.icons.image("circle", 14.0, Color32::from_rgb(148, 163, 184));
                let rejected_icon =
                    self.icons.image("x", 14.0, Color32::from_rgb(248, 113, 113));
                let stacked_icon =
                    self.icons.image("layers", 14.0, Color32::from_rgb(56, 189, 248));
                let unstacked_icon =
                    self.icons.image("list", 14.0, Color32::from_rgb(56, 189, 248));
                let tab = self.tab_mut();
                let prev_filter = tab.filter_mode;
                if ui
                    .selectable_label(
                        tab.filter_mode == FilterMode::All,
                        (all_icon, RichText::new(format!(" All ({total_count})"))),
                    )
                    .on_hover_text("Show all images")
                    .clicked()
                {
                    tab.filter_mode = FilterMode::All;
                }
                if ui
                    .selectable_label(
                        tab.filter_mode == FilterMode::Picked,
                        (
                            picked_icon,
                            RichText::new(format!(" {picked}"))
                                .color(Color32::from_rgb(52, 211, 153)),
                        ),
                    )
                    .on_hover_text(format!("Picked ({picked})"))
                    .clicked()
                {
                    tab.filter_mode = FilterMode::Picked;
                }
                if ui
                    .selectable_label(
                        tab.filter_mode == FilterMode::Unmarked,
                        (
                            unmarked_icon,
                            RichText::new(format!(" {unmarked}")),
                        ),
                    )
                    .on_hover_text(format!("Unmarked ({unmarked})"))
                    .clicked()
                {
                    tab.filter_mode = FilterMode::Unmarked;
                }
                if ui
                    .selectable_label(
                        tab.filter_mode == FilterMode::Rejected,
                        (
                            rejected_icon,
                            RichText::new(format!(" {rejected}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        ),
                    )
                    .on_hover_text(format!("Rejected ({rejected})"))
                    .clicked()
                {
                    tab.filter_mode = FilterMode::Rejected;
                }

                if let Some(grouping) = &tab.grouping_result {
                    let g_cnt = grouping.groups.len();
                    let stack_label = if tab.stack_groups {
                        format!(" Stacked ({g_cnt})")
                    } else {
                        " Unstacked".to_string()
                    };
                    let stack_icon = if tab.stack_groups {
                        stacked_icon
                    } else {
                        unstacked_icon
                    };
                    if ui
                        .selectable_label(
                            tab.stack_groups,
                            (
                                stack_icon,
                                RichText::new(stack_label)
                                    .color(Color32::from_rgb(56, 189, 248)),
                            ),
                        )
                        .on_hover_text("Toggle between stacked groups and flat unstacked thumbnails")
                        .clicked()
                    {
                        tab.stack_groups = !tab.stack_groups;
                        tab.rebuild_visible_list(None);
                    }
                    ui.selectable_value(
                        &mut tab.filter_mode,
                        FilterMode::Grouped,
                        RichText::new(format!("Grp ({g_cnt})"))
                            .color(Color32::from_rgb(56, 189, 248)),
                    )
                    .on_hover_text("Show only images in similar burst groups");
                    ui.selectable_value(
                        &mut tab.filter_mode,
                        FilterMode::BestPerGroup,
                        RichText::new("Best/Grp").color(Color32::from_rgb(52, 211, 153)),
                    )
                    .on_hover_text("Show only the #1 sharpest frame per group");
                }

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

            {
                let peak_on = self.inspection.focus_peaking;
                let clip_on = self.inspection.show_clipping;
                let af_on = self.show_focus_point;
                let track_on = self.subject_tracking_zoom;
                let tree_on = self.show_folder_tree;
                let strip_on = self.show_filmstrip;
                let info_on = self.show_inspector;

                let muted = Color32::from_rgb(140, 150, 160);
                let tint = |on: bool| if on { Color32::WHITE } else { muted };

                let current_raw_mode = self.profile.raw_view_mode;
                let mut next_raw_mode = current_raw_mode;
                let raw_tip = self.profile.shortcuts.tooltip(
                    "Default RAW decode mode while navigating",
                    rawsuite_pick_io::keybindings::ShortcutAction::ToggleFullRaw,
                );
                egui::ComboBox::from_id_salt("raw_view_mode_combo")
                    .width(72.0)
                    .selected_text(current_raw_mode.short_label())
                    .show_ui(ui, |ui| {
                        for &mode in rawsuite_pick_io::persistence::RawViewMode::ALL {
                            ui.selectable_value(&mut next_raw_mode, mode, mode.label());
                        }
                    })
                    .response
                    .on_hover_text(raw_tip);
                if next_raw_mode != current_raw_mode {
                    self.set_raw_view_mode(next_raw_mode);
                    raw_toggled = true;
                }

                let current_zoom_mode = self.profile.raw_zoom_mode;
                let mut next_zoom_mode = current_zoom_mode;
                egui::ComboBox::from_id_salt("raw_zoom_mode_combo")
                    .width(102.0)
                    .selected_text(current_zoom_mode.short_label())
                    .show_ui(ui, |ui| {
                        for &mode in rawsuite_pick_io::persistence::RawZoomMode::ALL {
                            ui.selectable_value(&mut next_zoom_mode, mode, mode.label());
                        }
                    })
                    .response
                    .on_hover_text("RAW decode mode when zoomed in (>= 115%)");
                if next_zoom_mode != current_zoom_mode {
                    self.set_raw_zoom_mode(next_zoom_mode);
                    raw_toggled = true;
                }
                if ui
                    .selectable_label(
                        peak_on,
                        (self.icons.image("focus_peak", 14.0, tint(peak_on)), ""),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "GPU Sobel Focus Peaking overlay",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleFocusPeaking,
                    ))
                    .clicked()
                {
                    self.inspection.focus_peaking = !self.inspection.focus_peaking;
                }
                if ui
                    .selectable_label(
                        clip_on,
                        (self.icons.image("warning", 14.0, tint(clip_on)), ""),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Highlight & Shadow clipping overlay",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleClipping,
                    ))
                    .clicked()
                {
                    self.inspection.show_clipping = !self.inspection.show_clipping;
                }
                if ui
                    .selectable_label(af_on, (self.icons.image("target", 14.0, tint(af_on)), ""))
                    .on_hover_text("Show camera AF focus point box overlay")
                    .clicked()
                {
                    self.show_focus_point = !self.show_focus_point;
                }
                if ui
                    .selectable_label(
                        track_on,
                        (self.icons.image("crosshair", 14.0, tint(track_on)), ""),
                    )
                    .on_hover_text(
                        "Center 1:1 zoom (double-click/Z) & navigation on AF subject focus point",
                    )
                    .clicked()
                {
                    self.subject_tracking_zoom = !self.subject_tracking_zoom;
                }

                ui.separator();

                if ui
                    .selectable_label(
                        tree_on,
                        (self.icons.image("folder", 14.0, tint(tree_on)), ""),
                    )
                    .on_hover_text("Toggle left folder hierarchy panel")
                    .clicked()
                {
                    self.show_folder_tree = !self.show_folder_tree;
                }
                if ui
                    .selectable_label(
                        strip_on,
                        (self.icons.image("filmstrip", 14.0, tint(strip_on)), ""),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Toggle bottom filmstrip",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleFilmstrip,
                    ))
                    .clicked()
                {
                    self.show_filmstrip = !self.show_filmstrip;
                }
                if ui
                    .selectable_label(info_on, (self.icons.image("info", 14.0, tint(info_on)), ""))
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Toggle right inspector panel",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleInspector,
                    ))
                    .clicked()
                {
                    self.show_inspector = !self.show_inspector;
                }
                if ui
                    .selectable_label(
                        self.is_fullscreen,
                        (
                            self.icons.image("maximize", 14.0, tint(self.is_fullscreen)),
                            "",
                        ),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Toggle Fullscreen",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleFullscreen,
                    ))
                    .clicked()
                {
                    self.set_fullscreen(ctx, !self.is_fullscreen);
                }
                let share_on = self.lan_share.is_some();
                let share_tip = if let Some(server) = &self.lan_share {
                    format!("Stop Local Share ({})", server.url())
                } else {
                    "Start Local Share & Copy URL".to_string()
                };
                let share_tint = if share_on {
                    Color32::from_rgb(56, 189, 248)
                } else {
                    Color32::from_rgb(148, 163, 184)
                };
                if ui
                    .selectable_label(share_on, (self.icons.image("share", 14.0, share_tint), ""))
                    .on_hover_text(share_tip)
                    .clicked()
                {
                    if self.lan_share.is_some() {
                        self.lan_share = None;
                        self.lan_share_renderer = None;
                        self.lan_share_status = "Stopped.".to_string();
                    } else {
                        match super::lan_share::LanShareServer::start(
                            super::lan_share::DEFAULT_LAN_PORT,
                        ) {
                            Ok(server) => {
                                let url = server.url();
                                ctx.copy_text(url.clone());
                                self.lan_share_status = format!("Sharing (copied): {url}");
                                self.lan_share = Some(server);
                                self.lan_share_dirty = true;
                            }
                            Err(err) => {
                                self.lan_share_status = err;
                            }
                        }
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(
                        self.show_about_modal,
                        (
                            self.icons.image("info", 15.0, Color32::WHITE),
                            RichText::new(" About"),
                        ),
                    )
                    .on_hover_text("About RawSuite: Pick")
                    .clicked()
                {
                    self.show_about_modal = !self.show_about_modal;
                }
                if ui
                    .selectable_label(
                        self.show_help_modal,
                        (
                            self.icons.image("help", 15.0, Color32::WHITE),
                            RichText::new(" Help"),
                        ),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Keyboard shortcuts",
                        rawsuite_pick_io::keybindings::ShortcutAction::ToggleHelp,
                    ))
                    .clicked()
                {
                    self.show_help_modal = !self.show_help_modal;
                }
                if ui
                    .selectable_label(
                        self.show_preferences_modal,
                        (
                            self.icons.image("settings", 15.0, Color32::WHITE),
                            RichText::new(" Settings"),
                        ),
                    )
                    .on_hover_text(self.profile.shortcuts.tooltip(
                        "Settings",
                        rawsuite_pick_io::keybindings::ShortcutAction::OpenSettings,
                    ))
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
            let prev_selected_name = self.tab().selected_entry().map(|e| e.file_name.clone());
            let mode = self.tab().sort_mode;
            self.sort_mode = mode;
            self.profile_dirty = true;
            sort_entries(&mut self.tab_mut().all_entries, mode);
            self.tab_mut()
                .rebuild_visible_list(prev_selected_name.as_deref());
            self.scroll_filmstrip_to_selected = true;
            self.trigger_current_decode();
        } else if filter_changed {
            self.tab_mut().rebuild_visible_list(None);
            self.trigger_current_decode();
        } else if raw_toggled {
            self.trigger_current_decode();
        }
    }
}
