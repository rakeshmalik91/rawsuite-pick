use super::*;

impl RawSuitePickApp {
    pub(super) fn render_right_inspector(&mut self, ui: &mut egui::Ui) {
        let (picked, unmarked, rejected) = self.tab().counts();
        let mem = self.memory_stats();
        let selected_entry = self.tab().selected_entry().cloned();
        let trash_history = self.tab().trash_history.clone();

        let mut req_trash: Option<TrashBatchKind> = None;
        let mut copy_dest: Option<PathBuf> = None;

        egui::ScrollArea::both()
            .auto_shrink([false, true])
            .wheel_scroll_multiplier(Vec2::new(1.0, 10.0))
            .show(ui, |ui| {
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

            let gpu_inspect_open = self.section_open("gpu_inspect", true);
            let gpu_inspect_salt = ("persisted_section", "gpu_inspect");
            let gpu_inspect_response =
                egui::CollapsingHeader::new(RichText::new("GPU Quick Inspect").strong().size(12.5))
                .id_salt(gpu_inspect_salt)
                .default_open(gpu_inspect_open)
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
            self.sync_section_state(
                ui.ctx(),
                gpu_inspect_response.header_response.id,
                "gpu_inspect",
                gpu_inspect_open,
            );

            ui.separator();

            let file_exif_open = self.section_open("file_exif", true);
            let file_exif_salt = ("persisted_section", "file_exif");
            let file_exif_response =
                egui::CollapsingHeader::new(RichText::new("File & EXIF").strong().size(12.5))
                .id_salt(file_exif_salt)
                .default_open(file_exif_open)
                .show(ui, |ui| {
                    if let Some(entry) = &selected_entry {
                        egui::CollapsingHeader::new(RichText::new("Summary").strong().size(11.5))
                            .id_salt("pick_exif_grp_summary")
                            .default_open(true)
                            .show(ui, |ui| {
                                let summary_col_w = (ui.available_width() * 0.62).max(110.0);
                                egui::Grid::new("exif_meta_grid")
                                    .num_columns(2)
                                    .spacing([8.0, 4.0])
                                    .max_col_width(summary_col_w)
                                    .striped(true)
                                    .show(ui, |ui| {
                                        kv_row(ui, "File", &entry.file_name);
                                        kv_row(
                                            ui,
                                            "Type",
                                            if entry.is_video {
                                                "Video"
                                            } else if entry.is_raw {
                                                "RAW Camera"
                                            } else {
                                                "Standard Image"
                                            },
                                        );
                                        kv_row(
                                            ui,
                                            "Size",
                                            &format!(
                                                "{:.2} MB",
                                                entry.file_size as f64 / (1024.0 * 1024.0)
                                            ),
                                        );
                                        if let Some(frame) = &self.current_frame
                                            && frame.path == entry.path
                                        {
                                            kv_row(
                                                ui,
                                                "Dims",
                                                &format!(
                                                    "{} × {} px",
                                                    frame.source_width, frame.source_height
                                                ),
                                            );
                                            kv_row(
                                                ui,
                                                "Pipeline",
                                                &format!(
                                                    "{} ({:.0} ms)",
                                                    frame.source_kind, frame.decode_ms
                                                ),
                                            );
                                        }
                                        let cam = format!(
                                            "{} {}",
                                            entry.exif.camera_make.as_deref().unwrap_or(""),
                                            entry.exif.camera_model.as_deref().unwrap_or("")
                                        )
                                        .trim()
                                        .to_string();
                                        if !cam.is_empty() {
                                            kv_row(ui, "Camera", &cam);
                                        }
                                        if let Some(lens) = &entry.exif.lens_model {
                                            kv_row(ui, "Lens", lens);
                                        }
                                        if let Some(fl) = entry.exif.focal_length_mm {
                                            kv_row(ui, "Focal", &format!("{fl:.1} mm"));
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
                                        if let Some(fp) = &entry.exif.focus_point {
                                            kv_row(
                                                ui,
                                                "Focus Point",
                                                &format!("({:.3}, {:.3})", fp.norm_x, fp.norm_y),
                                            );
                                        }
                                    });
                            });

                        let mut camera_tags = Vec::new();
                        let mut exposure_tags = Vec::new();
                        let mut image_tags = Vec::new();
                        let mut other_tags = Vec::new();
                        for (k, v) in &entry.exif.exif_fields {
                            let kl = k.to_ascii_lowercase();
                            if kl.contains("make")
                                || kl.contains("model")
                                || kl.contains("lens")
                                || kl.contains("focal")
                                || kl.contains("software")
                                || kl.contains("serial")
                                || kl.contains("firmware")
                                || kl.contains("body")
                            {
                                camera_tags.push((k.as_str(), v.as_str()));
                            } else if kl.contains("exposure")
                                || kl.contains("fnumber")
                                || kl.contains("aperture")
                                || kl.contains("shutter")
                                || kl.contains("iso")
                                || kl.contains("sensitivity")
                                || kl.contains("metering")
                                || kl.contains("whitebalance")
                                || kl.contains("flash")
                                || kl.contains("gain")
                                || kl.contains("contrast")
                                || kl.contains("saturation")
                                || kl.contains("sharpness")
                                || kl.contains("lightsource")
                                || kl.contains("scene")
                                || kl.contains("brightness")
                            {
                                exposure_tags.push((k.as_str(), v.as_str()));
                            } else if kl.contains("width")
                                || kl.contains("length")
                                || kl.contains("bits")
                                || kl.contains("compression")
                                || kl.contains("color")
                                || kl.contains("photometric")
                                || kl.contains("orientation")
                                || kl.contains("resolution")
                                || kl.contains("samples")
                                || kl.contains("planar")
                                || kl.contains("cfa")
                                || kl.contains("tile")
                                || kl.contains("strip")
                            {
                                image_tags.push((k.as_str(), v.as_str()));
                            } else {
                                other_tags.push((k.as_str(), v.as_str()));
                            }
                        }

                        for (group_id, title, rows) in [
                            ("pick_exif_grp_camera", "Camera & Lens", camera_tags),
                            ("pick_exif_grp_exposure", "Exposure & Metering", exposure_tags),
                            ("pick_exif_grp_image", "Image & Color", image_tags),
                            ("pick_exif_grp_other", "Date, GPS & Other", other_tags),
                        ] {
                            if rows.is_empty() {
                                continue;
                            }
                            egui::CollapsingHeader::new(
                                RichText::new(format!("{title} ({})", rows.len()))
                                    .strong()
                                    .size(11.5),
                            )
                            .id_salt(group_id)
                            .default_open(false)
                            .show(ui, |ui| {
                                let max_col_w = (ui.available_width() * 0.62).max(110.0);
                                egui::Grid::new(format!("{group_id}_grid"))
                                    .num_columns(2)
                                    .spacing([8.0, 3.0])
                                    .max_col_width(max_col_w)
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for (k, v) in rows {
                                            kv_row(ui, k, v);
                                        }
                                    });
                            });
                        }
                    } else {
                        ui.label(
                            RichText::new("No file selected")
                                .size(11.5)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                    }
                });
            self.sync_section_state(
                ui.ctx(),
                file_exif_response.header_response.id,
                "file_exif",
                file_exif_open,
            );

            ui.separator();

            let cull_trash_open = self.section_open("cull_trash", true);
            let cull_trash_salt = ("persisted_section", "cull_trash");
            let cull_trash_response =
                egui::CollapsingHeader::new(RichText::new("Cull & Safe Trash Actions").strong().size(12.5))
                .id_salt(cull_trash_salt)
                .default_open(cull_trash_open)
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
                            egui::Button::new((
                                self.icons.image("trash", 16.0, Color32::WHITE),
                                format!(" Move Rejected to Trash ({rejected})"),
                            ))
                            .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Rejected);
                    }

                    if ui
                        .add_enabled(
                            picked > 0,
                            egui::Button::new((
                                self.icons.image("trash", 16.0, Color32::WHITE),
                                format!(" Move Flagged to Trash ({picked})"),
                            ))
                            .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::PickedFlagged);
                    }

                    if ui
                        .add_enabled(
                            unmarked > 0,
                            egui::Button::new((
                                self.icons.image("trash", 16.0, Color32::WHITE),
                                format!(" Move Unmarked to Trash ({unmarked})"),
                            ))
                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Unmarked);
                    }

                    ui.add_space(4.0);
                    let mut req_unmark_all = false;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                picked + rejected > 0,
                                egui::Button::new((
                                    self.icons.image("circle", 16.0, Color32::WHITE),
                                    " Unmark All",
                                )),
                            )
                            .on_hover_text("Reset all Picked and Rejected flags in this folder to Unmarked")
                            .clicked()
                        {
                            req_unmark_all = true;
                        }
                        if ui
                            .add_enabled(
                                picked > 0,
                                egui::Button::new((
                                    self.icons.image("copy", 16.0, Color32::WHITE),
                                    " Copy Picks...",
                                )),
                            )
                            .on_hover_text("Copy all Picked/Flagged photos to a destination folder")
                            .clicked()
                        {
                            copy_dest = rfd::FileDialog::new().pick_folder();
                        }
                        if ui
                            .button((
                                self.icons.image("tag", 16.0, Color32::WHITE),
                                " Export XMP",
                            ))
                            .on_hover_text("Write Lightroom-compatible .xmp sidecars for flagged/rated photos")
                            .clicked()
                        {
                            match export_xmp_sidecars(&self.tab().all_entries) {
                                Ok(n) => self.set_toast(format!("Exported {n} XMP sidecar file(s)."), false),
                                Err(e) => self.set_toast(e, true),
                            }
                        }
                    });
                    if req_unmark_all {
                        self.unmark_all_entries();
                    }
                });
            self.sync_section_state(
                ui.ctx(),
                cull_trash_response.header_response.id,
                "cull_trash",
                cull_trash_open,
            );

            let has_develop = self
                .profile
                .rawsuite_develop_path
                .as_ref()
                .is_some_and(|p| p.is_file());
            let has_starstacker = self
                .profile
                .rawsuite_starstacker_path
                .as_ref()
                .is_some_and(|p| p.is_file());
            let has_lightroom = self
                .profile
                .lightroom_path
                .as_ref()
                .is_some_and(|p| p.is_file());
            let has_gimp = self
                .profile
                .gimp_path
                .as_ref()
                .is_some_and(|p| p.is_file());

            if has_develop || has_starstacker || has_lightroom || has_gimp {
                ui.separator();
                let external_editor_open = self.section_open("external_editor", true);
                let external_editor_salt = ("persisted_section", "external_editor");
                let external_editor_response =
                    egui::CollapsingHeader::new(RichText::new("External Editor").strong().size(12.5))
                    .id_salt(external_editor_salt)
                    .default_open(external_editor_open)
                    .show(ui, |ui| {
                        let selected_path_for_edit = self.tab().selected_entry().map(|e| e.path.clone());
                        let active_folder_for_stacker = self.tab().folder.clone();
                        if has_develop {
                            let develop_supported = selected_path_for_edit
                                .as_deref()
                                .is_some_and(is_supported_by_develop);
                            let resp = ui.add_enabled(
                                develop_supported,
                                egui::Button::new((
                                    self.icons.image("palette", 16.0, Color32::WHITE),
                                    " Edit in RawSuite: Develop",
                                ))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                            );
                            let resp = if selected_path_for_edit.is_some() && !develop_supported {
                                resp.on_disabled_hover_text(
                                    "File format is not supported by RawSuite: Develop",
                                )
                            } else {
                                resp.on_hover_text(self.profile.shortcuts.tooltip(
                                    "Open selected photo in RawSuite: Develop",
                                    rawsuite_pick_io::keybindings::ShortcutAction::OpenInDevelop,
                                ))
                            };
                            if resp.clicked()
                                && let Some(p) = &selected_path_for_edit
                            {
                                self.launch_rawsuite_develop(p);
                            }
                            ui.add_space(4.0);
                        }
                        if has_starstacker {
                            if ui
                                .add_enabled(
                                    active_folder_for_stacker.is_some(),
                                    egui::Button::new((
                                    self.icons.image("layers", 16.0, Color32::WHITE),
                                    " Open Folder in RawSuite: StarStacker",
                                ))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                                )
                                .on_hover_text("Open the active folder in RawSuite - StarStacker")
                                .clicked()
                                && let Some(folder) = &active_folder_for_stacker
                            {
                                self.launch_rawsuite_starstacker(folder);
                            }
                            ui.add_space(4.0);
                        }
                        if has_lightroom {
                            let lr_supported = selected_path_for_edit
                                .as_deref()
                                .is_some_and(is_supported_by_lightroom);
                            let resp = ui.add_enabled(
                                lr_supported,
                                egui::Button::new((
                                    self.icons.image("camera", 16.0, Color32::WHITE),
                                    " Edit in Lightroom",
                                ))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                            );
                            let resp = if selected_path_for_edit.is_some() && !lr_supported {
                                resp.on_disabled_hover_text(
                                    "Only images and RAW images can be opened in Lightroom",
                                )
                            } else {
                                resp.on_hover_text("Open selected photo in Adobe Lightroom")
                            };
                            if resp.clicked()
                                && let Some(p) = &selected_path_for_edit
                            {
                                self.launch_lightroom(p);
                            }
                            ui.add_space(4.0);
                        }
                        if has_gimp {
                            let gimp_supported = selected_path_for_edit
                                .as_deref()
                                .is_some_and(is_supported_by_gimp);
                            let resp = ui.add_enabled(
                                gimp_supported,
                                egui::Button::new((
                                    self.icons.image("brush", 16.0, Color32::WHITE),
                                    " Edit in GIMP",
                                ))
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                            );
                            let resp = if selected_path_for_edit.is_some() && !gimp_supported {
                                resp.on_disabled_hover_text(
                                    "Only non-RAW images can be opened in GIMP",
                                )
                            } else {
                                resp.on_hover_text("Open selected photo in GIMP")
                            };
                            if resp.clicked()
                                && let Some(p) = &selected_path_for_edit
                            {
                                self.launch_gimp(p);
                            }
                        }
                    });
                self.sync_section_state(
                    ui.ctx(),
                    external_editor_response.header_response.id,
                    "external_editor",
                    external_editor_open,
                );
            }

            ui.separator();
            let export_open = self.section_open("export", false);
            let export_salt = ("persisted_section", "export");
            let selected_export_count = self.tab().selected_entries_in_order().len();
            let can_export = selected_export_count > 0;
            let mut req_quick_export: Option<ExportFormat> = None;
            let export_response =
                egui::CollapsingHeader::new(RichText::new("Export").strong().size(12.5))
                .id_salt(export_salt)
                .default_open(export_open)
                .show(ui, |ui| {
                    let main_export_label = if selected_export_count > 1 {
                        format!(" Export ({selected_export_count} selected)...")
                    } else {
                        " Export...".to_string()
                    };
                    if ui
                        .add_enabled(
                            can_export,
                            egui::Button::new((
                                self.icons.image("export", 16.0, Color32::WHITE),
                                self.profile.shortcuts.tooltip(
                                    &main_export_label,
                                    rawsuite_pick_io::keybindings::ShortcutAction::Export,
                                ),
                            ))
                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        self.show_export_modal = true;
                    }
                    ui.add_space(4.0);
                    let jpeg_label = if selected_export_count > 1 {
                        format!("Quick Export JPEG (92%) ({selected_export_count})")
                    } else {
                        "Quick Export JPEG (92%)".to_string()
                    };
                    if ui
                        .add_enabled(
                            can_export,
                            egui::Button::new(jpeg_label)
                                .min_size(Vec2::new(ui.available_width(), 26.0)),
                        )
                        .clicked()
                    {
                        req_quick_export = Some(ExportFormat::Jpeg { quality: 92 });
                    }
                    let png_label = if selected_export_count > 1 {
                        format!("Export PNG ({selected_export_count})")
                    } else {
                        "Export PNG".to_string()
                    };
                    if ui
                        .add_enabled(
                            can_export,
                            egui::Button::new(png_label)
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        req_quick_export = Some(ExportFormat::Png);
                    }
                    let tiff_label = if selected_export_count > 1 {
                        format!("Export TIFF16 ({selected_export_count})")
                    } else {
                        "Export TIFF16".to_string()
                    };
                    if ui
                        .add_enabled(
                            can_export,
                            egui::Button::new(tiff_label)
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        req_quick_export = Some(ExportFormat::Tiff16);
                    }
                });
            self.sync_section_state(
                ui.ctx(),
                export_response.header_response.id,
                "export",
                export_open,
            );
            if let Some(fmt) = req_quick_export {
                self.export_current_quick(&ui.ctx().clone(), fmt);
            }

            ui.separator();
            let dup_count = self.tab().duplicate_paths.len();
            let group_count = self
                .tab()
                .grouping_result
                .as_ref()
                .map(|g| g.groups.len())
                .unwrap_or(0);
            let has_entries = !self.tab().all_entries.is_empty();
            let tool_busy = self.active_tool_job.is_some();
            let mut req_rename = false;
            let mut req_find_dups = false;
            let mut req_group_similar = false;
            let mut req_clear_groups = false;
            if let Some(job) = &self.active_tool_job {
                let done = job.done.load(std::sync::atomic::Ordering::Relaxed);
                let total = job.total.load(std::sync::atomic::Ordering::Relaxed);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(
                        RichText::new(job.label)
                            .size(11.5)
                            .color(Color32::from_rgb(56, 189, 248)),
                    );
                });
                if total > 0 {
                    let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .desired_width((ui.available_width() - 62.0).max(80.0))
                                .text(format!("{done}/{total}")),
                        );
                        if ui.small_button("Cancel").clicked() {
                            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    });
                }
                ui.add_space(4.0);
            }

            let grouping_open = self.section_open("grouping", true);
            let grouping_salt = ("persisted_section", "grouping");
            let grouping_response =
                egui::CollapsingHeader::new(RichText::new("Similar & Burst Grouping").strong().size(12.5))
                    .id_salt(grouping_salt)
                    .default_open(grouping_open)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Grouping:").size(11.0).color(Color32::from_rgb(148, 163, 184)));
                            egui::ComboBox::from_id_salt("grouping_mode_combo")
                                .width((ui.available_width() - 4.0).max(110.0))
                                .selected_text(self.grouping_mode.label())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.grouping_mode,
                                        rawsuite_pick_core::GroupingMode::BurstAndVisualSimilarity,
                                        "Burst + Visual Similarity",
                                    );
                                    ui.selectable_value(
                                        &mut self.grouping_mode,
                                        rawsuite_pick_core::GroupingMode::BurstTimeGapOnly,
                                        "Burst Time Gap Only",
                                    );
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Burst gap:").size(11.0).color(Color32::from_rgb(148, 163, 184)));
                            ui.add(
                                egui::DragValue::new(&mut self.grouping_burst_gap_ms)
                                    .range(50..=60000)
                                    .speed(50.0)
                                    .suffix(" ms"),
                            )
                            .on_hover_text("Maximum capture-time gap in milliseconds between consecutive burst frames (e.g. 500 ms or 4000 ms)");
                        });
                        if self.grouping_mode == rawsuite_pick_core::GroupingMode::BurstAndVisualSimilarity {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Similarity:").size(11.0).color(Color32::from_rgb(148, 163, 184)));
                                egui::ComboBox::from_id_salt("similarity_sensitivity_combo")
                                    .width((ui.available_width() - 4.0).max(110.0))
                                    .selected_text(self.similarity_sensitivity.label())
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.similarity_sensitivity,
                                            rawsuite_pick_core::SimilaritySensitivity::Strict,
                                            "Strict (0.94)",
                                        );
                                        ui.selectable_value(
                                            &mut self.similarity_sensitivity,
                                            rawsuite_pick_core::SimilaritySensitivity::Balanced,
                                            "Balanced (0.90)",
                                        );
                                        ui.selectable_value(
                                            &mut self.similarity_sensitivity,
                                            rawsuite_pick_core::SimilaritySensitivity::Loose,
                                            "Loose (0.85)",
                                        );
                                        ui.selectable_value(
                                            &mut self.similarity_sensitivity,
                                            rawsuite_pick_core::SimilaritySensitivity::Custom(self.similarity_custom_thresh),
                                            "Custom",
                                        );
                                    });
                            });
                            if matches!(self.similarity_sensitivity, rawsuite_pick_core::SimilaritySensitivity::Custom(_)) {
                                ui.add(
                                    egui::Slider::new(&mut self.similarity_custom_thresh, 0.75..=0.98)
                                        .text("Threshold")
                                        .fixed_decimals(2),
                                );
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.grouping_pick_sharpest, "Pick sharpest")
                                .on_hover_text("Automatically mark the sharpest frame(s) in each group as Picked");
                            if self.grouping_pick_sharpest {
                                ui.label(RichText::new("Count:").size(11.0).color(Color32::from_rgb(148, 163, 184)));
                                ui.add(
                                    egui::DragValue::new(&mut self.grouping_pick_count)
                                        .range(1..=10)
                                        .speed(0.1),
                                )
                                .on_hover_text("How many sharpest frames to pick per group");
                            }
                        });
                        ui.add_space(3.0);
                        if ui
                            .add_enabled(
                                has_entries && !tool_busy,
                                egui::Button::new((
                                self.icons.image("users", 16.0, Color32::WHITE),
                                " Group Similar Photo",
                            ))
                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                            )
                            .on_hover_text(
                                "Group burst / visually similar frames into stacks and optionally pick the sharpest frame(s)",
                            )
                            .clicked()
                        {
                            req_group_similar = true;
                        }
                        if group_count > 0 {
                            ui.add_space(3.0);
                            ui.checkbox(
                                &mut self.include_ungrouped_in_picks,
                                "Include ungrouped singles",
                            )
                            .on_hover_text(
                                "Also mark standalone (ungrouped) images as Picked so they aren't missed",
                            );
                            let mut req_mark_picks = false;
                            let pick_n = self.grouping_pick_count.max(1);
                            ui.horizontal(|ui| {
                                if ui
                                    .button((
                                        self.icons.image("check", 16.0, Color32::from_rgb(52, 211, 153)),
                                        format!(" Pick Top {pick_n} ({group_count})"),
                                    ))
                                    .on_hover_text(
                                        "Mark the sharpest top N frame(s) in each group (and ungrouped singles if checked) as Picked",
                                    )
                                    .clicked()
                                {
                                    req_mark_picks = true;
                                }
                                if ui.button("Clear").clicked() {
                                    req_clear_groups = true;
                                }
                            });
                            if req_mark_picks {
                                self.mark_all_group_picks();
                            }
                        }
                    });
            self.sync_section_state(
                ui.ctx(),
                grouping_response.header_response.id,
                "grouping",
                grouping_open,
            );

            let batch_tools_open = self.section_open("batch_tools", false);
            let batch_tools_salt = ("persisted_section", "batch_tools");
            let batch_tools_response =
                egui::CollapsingHeader::new(RichText::new("Batch Tools").strong().size(12.5))
                .id_salt(batch_tools_salt)
                .default_open(batch_tools_open)
                .show(ui, |ui| {
                    if ui
                        .add_enabled(
                            has_entries && !tool_busy,
                            egui::Button::new((
                                self.icons.image("calendar", 16.0, Color32::WHITE),
                                " Rename by Date Taken",
                            ))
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
                            egui::Button::new((
                                self.icons.image("duplicate", 16.0, Color32::WHITE),
                                " Find Exact Duplicates",
                            ))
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
                            egui::Button::new((
                                self.icons.image("trash", 16.0, Color32::WHITE),
                                format!(" Move Duplicates to Trash ({dup_count})"),
                            ))
                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                        )
                        .on_hover_text("Move marked exact duplicates to Windows Recycle Bin")
                        .clicked()
                    {
                        req_trash = Some(TrashBatchKind::Duplicates);
                    }
                });
            self.sync_section_state(
                ui.ctx(),
                batch_tools_response.header_response.id,
                "batch_tools",
                batch_tools_open,
            );
            if req_rename {
                self.start_rename_by_date_job(&ui.ctx().clone());
            }
            if req_find_dups {
                self.start_find_duplicates_job(&ui.ctx().clone());
            }
            if req_group_similar {
                self.start_group_similar_job(&ui.ctx().clone());
            }
            if req_clear_groups {
                self.clear_tab_grouping();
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

    pub(super) fn copy_picked_to_folder(&mut self, dest: &Path) {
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

    pub(super) fn render_action_dock(&mut self, ui: &mut egui::Ui, viewport_size: Vec2) {
        let (picked_count, _, rejected_count) = self.tab().counts();
        let selected = self.tab().selected_entry();
        let current_flag = selected.map(|e| e.flag).unwrap_or(CullFlag::Unmarked);
        let current_rating = selected.map(|e| e.rating).unwrap_or(0);
        let has_selection = selected.is_some();
        let selected_pos = self.tab().selected_visible_pos;
        let visible_len = self.tab().visible_indices.len();

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    selected_pos + 1 < visible_len,
                    egui::Button::new(self.icons.image("arrow_right", 18.0, Color32::WHITE))
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(52.0, 48.0)),
                )
                .on_hover_text("Next image [→ / Space]")
                .clicked()
            {
                self.step_selection(1);
            }

            egui::ScrollArea::horizontal()
                .id_salt("action_dock_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);

                    if ui
                        .add_enabled(
                            selected_pos > 0,
egui::Button::new(self.icons.image("arrow_left", 18.0, Color32::WHITE))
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
                        self.icons.image(
                            "check",
                            20.0,
                            if pick_selected {
                                Color32::from_rgb(6, 24, 16)
                            } else {
                                Color32::from_rgb(167, 243, 208)
                            },
                        ),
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Flag / Pick",
                            rawsuite_pick_io::keybindings::ShortcutAction::Pick,
                        ))
                        .clicked()
                    {
                        self.set_current_flag(CullFlag::Picked);
                    }

                    let unmark_selected = current_flag == CullFlag::Unmarked;
                    let unmark_btn = egui::Button::new(
                        self.icons.image("circle", 19.0, Color32::from_rgb(226, 232, 240)),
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Unmark",
                            rawsuite_pick_io::keybindings::ShortcutAction::Unmark,
                        ))
                        .clicked()
                    {
                        self.set_current_flag(CullFlag::Unmarked);
                    }

                    let rej_selected = current_flag == CullFlag::Rejected;
                    let rej_btn = egui::Button::new(
                        self.icons.image(
                            "x",
                            20.0,
                            if rej_selected {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(254, 202, 202)
                            },
                        ),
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Reject",
                            rawsuite_pick_io::keybindings::ShortcutAction::Reject,
                        ))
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
                                                let num_color = if lit || hovered {
                                                    Color32::WHITE
                                                } else if has_selection {
                                                    Color32::from_rgb(226, 232, 240)
                                                } else {
                                                    Color32::from_rgb(148, 163, 184)
                                                };
                                                let num_galley = ui.painter().layout_no_wrap(
                                                    star.to_string(),
                                                    egui::FontId::proportional(13.0),
                                                    num_color,
                                                );
                                                let num_pos = rect.center() - num_galley.size() / 2.0;
                                                ui.painter().galley(num_pos, num_galley, num_color);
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

                    let cur_enabled = has_selection;
                    let trash_cur_btn = egui::Button::new(
                        self.icons.image("trash", 18.0, Color32::from_rgb(254, 215, 170)),
                    )
                    .fill(if cur_enabled {
                        Color32::from_rgb(74, 37, 20)
                    } else {
                        Color32::from_rgb(45, 58, 82)
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if cur_enabled {
                            Color32::from_rgb(234, 88, 12)
                        } else {
                            Color32::from_rgb(100, 116, 139)
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(52.0, 48.0));
                    let resp = ui.add(trash_cur_btn).on_hover_text(
                        self.profile.shortcuts.tooltip(
                            "Move current photo to OS Recycle Bin (never permanently deleted)",
                            rawsuite_pick_io::keybindings::ShortcutAction::TrashCurrent,
                        ),
                    );
                    if cur_enabled && resp.clicked() {
                        self.request_trash_modal(TrashBatchKind::CurrentOnly);
                    }

                    let rej_enabled = rejected_count > 0;
                    let trash_rej_btn = egui::Button::new((
                        self.icons.image("trash", 16.0, Color32::WHITE),
                        RichText::new(format!(" {rejected_count}"))
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    ))
                    .fill(if rej_enabled {
                        Color32::from_rgb(153, 27, 27)
                    } else {
                        Color32::from_rgb(45, 58, 82)
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if rej_enabled {
                            Color32::from_rgb(248, 113, 113)
                        } else {
                            Color32::from_rgb(100, 116, 139)
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(82.0, 48.0));
                    let resp = ui.add(trash_rej_btn).on_hover_text(self.profile.shortcuts.tooltip(
                        &format!("Move all Rejected photos ({rejected_count}) to Recycle Bin"),
                        rawsuite_pick_io::keybindings::ShortcutAction::TrashRejected,
                    ));
                    if rej_enabled && resp.clicked() {
                        self.request_trash_modal(TrashBatchKind::Rejected);
                    }

                    let flag_enabled = picked_count > 0;
                    let trash_flagged_btn = egui::Button::new((
                        self.icons.image("trash", 16.0, Color32::WHITE),
                        RichText::new(format!(" {picked_count}"))
                            .size(14.5)
                            .strong()
                            .color(Color32::from_rgb(254, 243, 199)),
                    ))
                    .fill(if flag_enabled {
                        Color32::from_rgb(92, 54, 16)
                    } else {
                        Color32::from_rgb(45, 58, 82)
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if flag_enabled {
                            Color32::from_rgb(245, 158, 11)
                        } else {
                            Color32::from_rgb(100, 116, 139)
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(82.0, 48.0));
                    let resp = ui.add(trash_flagged_btn).on_hover_text(self.profile.shortcuts.tooltip(
                        &format!("Move all Flagged photos ({picked_count}) to Recycle Bin"),
                        rawsuite_pick_io::keybindings::ShortcutAction::TrashPicked,
                    ));
                    if flag_enabled && resp.clicked() {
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Fit to screen",
                            rawsuite_pick_io::keybindings::ShortcutAction::FitScreen,
                        ))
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Toggle 100% zoom",
                            rawsuite_pick_io::keybindings::ShortcutAction::ToggleZoom,
                        ))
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
                        .on_hover_text(self.profile.shortcuts.tooltip(
                            "Auto-advance after flagging or rating",
                            rawsuite_pick_io::keybindings::ShortcutAction::ToggleAutoAdvance,
                        ))
                        .clicked()
                    {
                        self.auto_advance = !self.auto_advance;
                    }
                });
            });
        });
    }
}
