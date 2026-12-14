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

                let frame_resp = egui::Frame::new()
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
                if frame_resp.response.middle_clicked() && self.tabs.len() > 1 {
                    close_req = Some(idx);
                }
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
                && let Some(sel) = self.tab().selected_entry().cloned() {
                    self.pin_compare_image(sel.path, sel.exif.focus_point);
                }
            if ui
                .selectable_value(&mut self.view_mode, ViewMode::MultiCompare, "◧5")
                .on_hover_text("Multi-Slider Compare view (up to 5) [S]")
                .clicked()
                && self.multi_compare_pins.is_empty()
                && let Some(sel) = self.tab().selected_entry().cloned() {
                    self.add_multi_compare_pin(sel.path, sel.exif.focus_point);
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
                    RichText::new(format!("✓ {picked}")).color(Color32::from_rgb(52, 211, 153)),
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
                    RichText::new(format!("✕ {rejected}")).color(Color32::from_rgb(248, 113, 113)),
                )
                .on_hover_text(format!("Rejected ({rejected})"));

                if let Some(grouping) = &tab.grouping_result {
                    let g_cnt = grouping.groups.len();
                    let stack_label = if tab.stack_groups {
                        format!("📚 Stacked ({g_cnt})")
                    } else {
                        "📑 Unstacked".to_string()
                    };
                    if ui
                        .selectable_label(tab.stack_groups, RichText::new(stack_label).color(Color32::from_rgb(56, 189, 248)))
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
                .on_hover_text(
                    "Center 1:1 zoom (double-click/Z) & navigation on AF subject focus point",
                );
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
