use super::*;

impl RawSuitePickApp {
    pub(super) fn render_loupe_or_compare(&mut self, ui: &mut egui::Ui) -> Vec2 {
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
                        RichText::new("Supports camera RAW, JPEG, PNG, WebP, TIFF, MP4, MOV, AVI, MKV, and WebM")
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                });
            });
            return avail_rect.size();
        }

        if self.view_mode == ViewMode::SplitCompare {
            self.render_split_compare_canvas(ui, avail_rect);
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

    pub(super) fn render_single_gpu_canvas(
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

        let pinch = ui
            .input(|i| i.multi_touch())
            .filter(|touch| resp.hovered() && rect.contains(touch.center_pos));
        if let Some(touch) = pinch {
            let anchor = (touch.center_pos - rect.center()) / rect.size().max(Vec2::splat(1.0));
            if apply_zoom_at_anchor(
                &mut self.zoom,
                &mut self.pan_norm,
                anchor,
                touch.zoom_delta,
                0.25,
                16.0,
            ) {
                self.fit_mode = (self.zoom - 1.0).abs() < 0.02;
                if self.zoom >= 1.15 {
                    self.trigger_current_decode();
                }
            }
        }

        if pinch.is_none() && resp.hovered() {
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
            } else if self.swipe_navigation_enabled
                && self.fit_mode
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
        if pinch.is_none() {
            if resp.drag_started() {
                self.swipe_accum_x = 0.0;
                self.swipe_triggered = false;
            }
            if resp.dragged() {
                if self.fit_mode && self.swipe_navigation_enabled {
                    self.swipe_accum_x += resp.drag_delta().x;
                    if !self.swipe_triggered && self.swipe_accum_x.abs() >= 60.0 {
                        if self.swipe_accum_x < 0.0 {
                            self.step_selection(1);
                        } else {
                            self.step_selection(-1);
                        }
                        self.swipe_triggered = true;
                    }
                } else if !self.fit_mode {
                    let delta = resp.drag_delta() / rect.size().max(Vec2::splat(1.0));
                    self.pan_norm += delta;
                }
            }
            if resp.double_clicked() {
                self.toggle_100_percent_zoom(rect.size());
            }
        }

        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(12, 15, 22));

        if let Some(frame) = frame_opt {
            if frame.source_kind == "Video" {
                if let Some(texture) = &self.video_texture {
                    let image_rect = video_draw_rect(
                        rect,
                        Vec2::new(frame.width as f32, frame.height as f32),
                        self.zoom,
                        self.pan_norm,
                    );
                    ui.painter().with_clip_rect(rect).image(
                        texture.id(),
                        image_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Buffering video...",
                        FontId::proportional(14.0),
                        Color32::from_rgb(148, 163, 184),
                    );
                }
            } else {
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
                        split_clip_x: None,
                    },
                );
                ui.painter().add(cb);

                if self.show_focus_point
                    && let Some(fp) = focus_point {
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
                if self.active_video_path.is_some() {
                    "Starting video playback..."
                } else {
                    "Decoding image..."
                },
                FontId::proportional(14.0),
                Color32::from_rgb(148, 163, 184),
            );
        }

        let is_selected_canvas = self.view_mode != ViewMode::Compare || slot_id == 1;
        if self.active_video_path.is_some() && is_selected_canvas {
            self.render_video_controls(ui, rect);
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

    fn render_split_compare_canvas(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.last_viewport_size = rect.size();
        let split_pos = self.split_compare_pos.clamp(0.05, 0.95);
        let split_x = rect.left() + rect.width() * split_pos;

        // Allocate the canvas interaction first, then interact with the divider handle on top
        // so egui's topmost-widget hit-testing gives the slider priority over canvas pan/swipe.
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let handle_center = Pos2::new(split_x, rect.center().y);
        let handle_hit = Rect::from_center_size(
            handle_center,
            Vec2::new(28.0, rect.height().max(40.0)),
        );
        let slider_resp = ui.interact(
            handle_hit,
            ui.scope_id().with("split_compare_slider"),
            Sense::drag(),
        );
        if slider_resp.hovered() || slider_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if slider_resp.dragged()
            && let Some(pos) = slider_resp.interact_pointer_pos()
            && rect.width() > 1.0
        {
            self.split_compare_pos = ((pos.x - rect.left()) / rect.width()).clamp(0.05, 0.95);
        }

        let hovered_any = resp.hovered() || slider_resp.hovered();
        let pinch = ui
            .input(|i| i.multi_touch())
            .filter(|touch| hovered_any && rect.contains(touch.center_pos));
        if let Some(touch) = pinch {
            let anchor = (touch.center_pos - rect.center()) / rect.size().max(Vec2::splat(1.0));
            if apply_zoom_at_anchor(
                &mut self.zoom,
                &mut self.pan_norm,
                anchor,
                touch.zoom_delta,
                0.25,
                16.0,
            ) {
                self.fit_mode = (self.zoom - 1.0).abs() < 0.02;
                if self.zoom >= 1.15 {
                    self.trigger_current_decode();
                }
            }
        }
        if pinch.is_none() && hovered_any {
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
            } else if self.swipe_navigation_enabled
                && self.fit_mode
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
        if pinch.is_none() && !slider_resp.dragged() {
            if resp.drag_started() {
                self.swipe_accum_x = 0.0;
                self.swipe_triggered = false;
            }
            if resp.dragged() {
                if self.fit_mode && self.swipe_navigation_enabled {
                    self.swipe_accum_x += resp.drag_delta().x;
                    if !self.swipe_triggered && self.swipe_accum_x.abs() >= 60.0 {
                        if self.swipe_accum_x < 0.0 {
                            self.step_selection(1);
                        } else {
                            self.step_selection(-1);
                        }
                        self.swipe_triggered = true;
                    }
                } else if !self.fit_mode {
                    let delta = resp.drag_delta() / rect.size().max(Vec2::splat(1.0));
                    self.pan_norm += delta;
                }
            }
            if resp.double_clicked() {
                self.toggle_100_percent_zoom(rect.size());
            }
        }

        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(12, 15, 22));

        let split_pos = self.split_compare_pos.clamp(0.05, 0.95);
        let split_x = rect.left() + rect.width() * split_pos;
        let left_rect = Rect::from_min_max(rect.min, Pos2::new(split_x, rect.max.y));
        let right_rect = Rect::from_min_max(Pos2::new(split_x, rect.min.y), rect.max);

        let pinned_banner = self.pinned_compare_path.as_ref().and_then(|p| {
            p.file_name()
                .map(|n| format!("PINNED A · {}", n.to_string_lossy()))
        });
        let pinned_fp = self.pinned_compare_focus;
        let right_sel = self.tab().selected_entry();
        let right_banner = right_sel.map(|e| format!("LIVE B · {}", e.file_name));
        let right_fp = right_sel.and_then(|e| e.exif.focus_point);

        let halves = [
            (0usize, left_rect, (0.0_f32, split_pos), self.compare_frame.clone(), pinned_fp),
            (1usize, right_rect, (split_pos, 1.0_f32), self.current_frame.clone(), right_fp),
        ];
        for (slot_id, clip_rect, clip_x, frame_opt, focus_point) in halves {
            if let Some(frame) = frame_opt {
                if frame.source_kind == "Video" {
                    if let Some(texture) = &self.video_texture {
                        let image_rect = video_draw_rect(
                            rect,
                            Vec2::new(frame.width as f32, frame.height as f32),
                            self.zoom,
                            self.pan_norm,
                        );
                        ui.painter().with_clip_rect(clip_rect).image(
                            texture.id(),
                            image_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                } else {
                    let key = GpuImageKey {
                        path: frame.path.clone(),
                        width: frame.width,
                        height: frame.height,
                        is_preview_fallback: frame.tier == DecodeTier::Thumbnail,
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
                            split_clip_x: Some(clip_x),
                        },
                    );
                    ui.painter().add(cb);

                    if self.show_focus_point
                        && let Some(fp) = focus_point
                    {
                        paint_focus_point_box(
                            &ui.painter().with_clip_rect(clip_rect),
                            rect,
                            frame.width,
                            frame.height,
                            self.zoom,
                            self.pan_norm,
                            fp,
                        );
                    }
                }
            }
        }

        // Divider line and center drag handle
        let painter = ui.painter();
        painter.line_segment(
            [Pos2::new(split_x, rect.top()), Pos2::new(split_x, rect.bottom())],
            Stroke::new(2.0, Color32::from_rgba_unmultiplied(248, 250, 252, 220)),
        );
        let handle_pos = Pos2::new(split_x, rect.center().y);
        painter.circle_filled(
            handle_pos,
            15.0,
            Color32::from_rgba_unmultiplied(15, 23, 42, 235),
        );
        painter.circle_stroke(
            handle_pos,
            15.0,
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(248, 250, 252, 230)),
        );
        painter.text(
            handle_pos,
            egui::Align2::CENTER_CENTER,
            "⇄",
            FontId::proportional(14.0),
            Color32::WHITE,
        );

        if let Some(title) = pinned_banner {
            draw_pill(
                painter,
                rect.left_top() + Vec2::new(14.0, 14.0),
                egui::Align2::LEFT_TOP,
                &title,
                Color32::from_rgba_unmultiplied(11, 15, 24, 210),
                Color32::from_rgb(226, 232, 240),
            );
        }
        if let Some(title) = right_banner {
            draw_pill(
                painter,
                rect.right_top() + Vec2::new(-14.0, 14.0),
                egui::Align2::RIGHT_TOP,
                &title,
                Color32::from_rgba_unmultiplied(11, 15, 24, 210),
                Color32::from_rgb(226, 232, 240),
            );
        }
    }

    fn render_video_controls(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let control_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 12.0, rect.bottom() - 54.0),
            Pos2::new(rect.right() - 12.0, rect.bottom() - 12.0),
        );
        let mut action = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(control_rect), |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(8, 12, 20, 220))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if self.video_playing {
                            if ui.small_button("Stop").clicked() {
                                action = Some(false);
                            }
                            ui.label("Playing");
                        } else if ui.small_button("Play").clicked() {
                            action = Some(true);
                        }
                        if let Some(duration) = self.video_duration {
                            ui.label(format!("{duration:.1} sec"));
                        }
                    });
                });
        });
        match action {
            Some(true) => self.restart_video(),
            Some(false) => self.stop_video(),
            None => {}
        }
    }

    pub(super) fn render_grid_view(&mut self, ui: &mut egui::Ui) {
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
        let mut clicked_modifiers = egui::Modifiers::NONE;
        let mut double_clicked = false;
        let mut toggle_stack: Option<rawsuite_pick_core::GroupId> = None;
        let mut quick_flag: Option<(usize, CullFlag)> = None;
        let mut context_action: Option<ThumbContextAction> = None;
        let mut missing_enqueue: Vec<(usize, PathBuf, String)> = Vec::new();

        let has_paste_file = self.has_pasteable_file();
        let has_active_folder = self.tab().folder.is_some();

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
                            let is_sel = self.tabs[self.active_tab_idx]
                                .is_path_selected(&entry.path, vis_pos);

                            let (outer_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(card_w, card_h),
                                Sense::click_and_drag(),
                            );
                            if resp.drag_started_by(egui::PointerButton::Primary) {
                                resp.dnd_set_drag_payload(entry.path.clone());
                            }
                            if resp.dragged_by(egui::PointerButton::Primary) {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            }
                            if resp.clicked() {
                                clicked_pos = Some(vis_pos);
                                clicked_modifiers = ui.input(|i| i.modifiers);
                            }
                            if resp.double_clicked() {
                                clicked_pos = Some(vis_pos);
                                clicked_modifiers = egui::Modifiers::NONE;
                                double_clicked = true;
                            }
                            resp.context_menu(|ui| {
                                render_thumb_context_menu(
                                    ui,
                                    entry_idx,
                                    entry,
                                    has_paste_file,
                                    has_active_folder,
                                    &mut context_action,
                                );
                            });

                            let stack_info = self.tabs[self.active_tab_idx]
                                .grouping_result
                                .as_ref()
                                .and_then(|g| {
                                    let assign = g.assignments.get(&entry.path)?;
                                    let size = g
                                        .groups
                                        .iter()
                                        .find(|grp| grp.id == assign.group_id)
                                        .map(|grp| grp.member_paths.len())
                                        .unwrap_or(1);
                                    Some((*assign, size))
                                });
                            let is_stack_collapsed = stack_info.is_some_and(|(assign, size)| {
                                size > 1
                                    && self.tabs[self.active_tab_idx].stack_groups
                                    && !self.tabs[self.active_tab_idx]
                                        .expanded_stacks
                                        .contains(&assign.group_id)
                            });
                            let in_expanded_box = stack_info.is_some_and(|(assign, _)| {
                                self.tabs[self.active_tab_idx].stack_groups
                                    && self.tabs[self.active_tab_idx]
                                        .expanded_stacks
                                        .contains(&assign.group_id)
                            });

                            if in_expanded_box {
                                let box_rect = outer_rect.expand2(Vec2::new(2.0, 2.0));
                                ui.painter().rect_filled(
                                    box_rect,
                                    CornerRadius::same(8),
                                    Color32::from_rgba_unmultiplied(14, 165, 233, 24),
                                );
                                ui.painter().rect_stroke(
                                    box_rect,
                                    CornerRadius::same(8),
                                    Stroke::new(1.5, Color32::from_rgb(56, 189, 248)),
                                    egui::StrokeKind::Inside,
                                );
                            }

                            let card_rect = if in_expanded_box {
                                outer_rect.shrink(4.0)
                            } else {
                                outer_rect
                            };

                            let border = if is_sel || is_stack_collapsed {
                                Color32::from_rgb(56, 189, 248)
                            } else {
                                match entry.flag {
                                    CullFlag::Picked => Color32::from_rgb(16, 185, 129),
                                    CullFlag::Rejected => Color32::from_rgb(239, 68, 68),
                                    CullFlag::Unmarked => Color32::from_rgb(42, 54, 74),
                                }
                            };

                            if is_stack_collapsed {
                                for (idx_layer, offset) in
                                    [Vec2::new(7.0, -5.0), Vec2::new(3.5, -2.5)]
                                        .into_iter()
                                        .enumerate()
                                {
                                    let stroke_col = if idx_layer == 0 {
                                        Color32::from_rgb(14, 165, 233)
                                    } else {
                                        Color32::from_rgb(56, 189, 248)
                                    };
                                    ui.painter().rect_filled(
                                        card_rect.translate(offset),
                                        CornerRadius::same(8),
                                        Color32::from_rgb(38, 52, 74),
                                    );
                                    ui.painter().rect_stroke(
                                        card_rect.translate(offset),
                                        CornerRadius::same(8),
                                        Stroke::new(1.5, stroke_col),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                            }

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
                            if entry.is_video {
                                paint_video_thumb_badge(ui.painter(), img_rect);
                            }

                            paint_grid_rating_badge(ui.painter(), img_rect, entry.rating);

                            if let Some((assign, group_size)) = stack_info {
                                let tab_ref = &self.tabs[self.active_tab_idx];
                                let is_expanded = tab_ref.expanded_stacks.contains(&assign.group_id);
                                let (badge_txt, badge_w, hover_txt) = if tab_ref.stack_groups {
                                    if !is_expanded {
                                        (
                                            format!("📚 {group_size} ▸"),
                                            62.0,
                                            format!("Expand {} stack ({group_size} frames) to look inside", assign.group_id),
                                        )
                                    } else {
                                        (
                                            format!("{} #{} ▾", assign.group_id, assign.rank),
                                            68.0,
                                            format!("Collapse {} stack", assign.group_id),
                                        )
                                    }
                                } else {
                                    (
                                        format!("{} #{} ({:.0})", assign.group_id, assign.rank, assign.composite_score),
                                        68.0,
                                        format!("{} rank #{} (score {:.1})", assign.group_id, assign.rank, assign.composite_score),
                                    )
                                };
                                let badge_bg = if assign.is_best {
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 235)
                                } else {
                                    Color32::from_rgba_unmultiplied(71, 85, 105, 230)
                                };
                                let grp_rect = Rect::from_min_size(
                                    Pos2::new(img_rect.min.x + 4.0, img_rect.min.y + 4.0),
                                    Vec2::new(badge_w, 18.0),
                                );
                                if tab_ref.stack_groups {
                                    let btn_resp = ui
                                        .interact(
                                            grp_rect,
                                            egui::Id::unique(("grid_stack_btn", tab_ref.id, entry.id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(hover_txt);
                                    let bg = if btn_resp.hovered() {
                                        Color32::from_rgb(56, 189, 248)
                                    } else {
                                        badge_bg
                                    };
                                    ui.painter().rect_filled(grp_rect, CornerRadius::same(4), bg);
                                    if btn_resp.clicked() {
                                        toggle_stack = Some(assign.group_id);
                                        if clicked_pos == Some(vis_pos) {
                                            clicked_pos = None;
                                        }
                                        double_clicked = false;
                                    }
                                } else {
                                    ui.painter().rect_filled(
                                        grp_rect,
                                        CornerRadius::same(4),
                                        badge_bg,
                                    );
                                }
                                ui.painter().text(
                                    grp_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    badge_txt,
                                    FontId::proportional(10.0),
                                    Color32::WHITE,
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
                                Stroke::new(
                                    if is_sel {
                                        2.5
                                    } else if is_stack_collapsed {
                                        1.8
                                    } else {
                                        1.0
                                    },
                                    border,
                                ),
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
        if let Some(gid) = toggle_stack {
            let tab = self.tab_mut();
            if !tab.expanded_stacks.remove(&gid) {
                tab.expanded_stacks.insert(gid);
            }
            tab.rebuild_visible_list(None);
            self.trigger_current_decode();
        }
        if let Some(pos) = clicked_pos {
            self.select_pos_with_modifiers(pos, clicked_modifiers, true);
            if double_clicked
                && let Some(path) = self.tab().selected_entry().map(|e| e.path.clone()) {
                    self.open_in_configured_double_click_app(&path);
                }
        }
        if let Some(drag_path) = egui::DragAndDrop::payload::<PathBuf>(ui.ctx()) {
            let drag_paths: Vec<PathBuf> = if self.tab().selected_paths.contains(drag_path.as_ref())
                && self.tab().selected_paths.len() > 1
            {
                self.tab().selected_paths.iter().cloned().collect()
            } else {
                vec![drag_path.as_ref().clone()]
            };
            if !win_shell::maybe_start_external_file_drag(ui.ctx(), &drag_paths)
                && let Some(pointer) = ui.ctx().pointer_interact_pos()
            {
                let label = if drag_paths.len() > 1 {
                    format!("Move {} files", drag_paths.len())
                } else {
                    let name = drag_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file");
                    format!("Move {name}")
                };
                egui::Area::new(egui::Id::unique("pick_grid_drag_preview"))
                    .interactable(false)
                    .fixed_pos(pointer + Vec2::new(14.0, 14.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(RichText::new(label).size(11.5));
                        });
                    });
            }
        }
        if let Some(action) = context_action {
            self.apply_thumb_context_action(action, ui.ctx());
        }
    }

    pub(super) fn apply_thumb_context_action(
        &mut self,
        action: ThumbContextAction,
        ctx: &egui::Context,
    ) {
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
            ThumbContextAction::CopyFile(path) => {
                self.copy_file_path_to_clipboard(&path);
            }
            ThumbContextAction::PasteFile => {
                if let Some(folder) = self.tab().folder.clone() {
                    self.paste_file_to_folder(&folder, ctx);
                }
            }
            ThumbContextAction::DuplicateFile(path) => {
                self.duplicate_file_action(&path, ctx);
            }
            ThumbContextAction::OpenContainingFolder(path) => {
                open_containing_folder(&path);
            }
            ThumbContextAction::TrashSingle(idx, path) => {
                if let Some(vis_pos) = self.tab().visible_indices.iter().position(|&i| i == idx) {
                    self.select_pos(vis_pos, false);
                }
                self.pending_trash_modal = Some(PendingTrashModal {
                    kind: TrashBatchKind::CurrentOnly,
                    targets: vec![path],
                });
            }
        }
    }
}

fn video_draw_rect(rect: Rect, image_size: Vec2, zoom: f32, pan_norm: Vec2) -> Rect {
    let viewport_size = rect.size().max(Vec2::splat(1.0));
    let image_size = image_size.max(Vec2::splat(1.0));
    let fit_scale = (viewport_size.x / image_size.x).min(viewport_size.y / image_size.y);
    let draw_size = image_size * fit_scale * zoom;
    Rect::from_center_size(rect.center() + pan_norm * viewport_size, draw_size)
}

fn paint_grid_rating_badge(painter: &egui::Painter, img_rect: Rect, rating: u8) {
    let rating = rating.min(5) as usize;
    if rating == 0 {
        return;
    }

    let star_step = 11.0;
    let badge_size = Vec2::new(rating as f32 * star_step + 4.0, 16.0);
    let badge_rect = Rect::from_min_size(
        Pos2::new(
            img_rect.max.x - badge_size.x - 4.0,
            img_rect.max.y - badge_size.y - 4.0,
        ),
        badge_size,
    );
    painter.rect_filled(
        badge_rect,
        CornerRadius::same(4),
        Color32::from_rgba_unmultiplied(15, 23, 42, 220),
    );
    for star in 0..rating {
        paint_star(
            painter,
            Pos2::new(
                badge_rect.min.x + 7.0 + star as f32 * star_step,
                badge_rect.center().y,
            ),
            4.5,
            Some(Color32::from_rgb(251, 191, 36)),
            Stroke::NONE,
        );
    }
}

fn apply_zoom_at_anchor(
    zoom: &mut f32,
    pan: &mut Vec2,
    anchor: Vec2,
    zoom_delta: f32,
    min_zoom: f32,
    max_zoom: f32,
) -> bool {
    if !zoom_delta.is_finite() || zoom_delta <= 0.0 || !zoom.is_finite() || *zoom <= 0.0 {
        return false;
    }

    let next_zoom = (*zoom * zoom_delta).clamp(min_zoom, max_zoom);
    if (next_zoom - *zoom).abs() < f32::EPSILON {
        return false;
    }

    let ratio = next_zoom / *zoom;
    *pan = (*pan - anchor) * ratio + anchor;
    *zoom = next_zoom;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_preview_fits_inside_viewport_without_distorting_aspect_ratio() {
        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(860.0, 540.0));
        let image = video_draw_rect(viewport, Vec2::new(1920.0, 1080.0), 1.0, Vec2::ZERO);

        assert!((image.width() - 860.0).abs() < 1e-4);
        assert!(image.height() < viewport.height());
        assert!((image.width() / image.height() - 16.0 / 9.0).abs() < 1e-4);
        assert_eq!(image.center(), viewport.center());
    }

    #[test]
    fn pinch_zoom_keeps_the_image_point_under_the_gesture_center() {
        let anchor = Vec2::new(0.23, -0.17);
        let mut zoom = 1.4;
        let mut pan = Vec2::new(-0.08, 0.12);
        let image_point = (anchor - pan) / zoom;

        assert!(apply_zoom_at_anchor(
            &mut zoom, &mut pan, anchor, 1.8, 0.25, 16.0
        ));

        assert!(((anchor - pan) / zoom - image_point).length() < 1e-5);
    }

    #[test]
    fn pinch_zoom_clamps_and_rejects_invalid_deltas() {
        let mut zoom = 2.0;
        let mut pan = Vec2::ZERO;

        assert!(apply_zoom_at_anchor(
            &mut zoom,
            &mut pan,
            Vec2::ZERO,
            100.0,
            0.25,
            16.0
        ));
        assert_eq!(zoom, 16.0);
        assert!(!apply_zoom_at_anchor(
            &mut zoom,
            &mut pan,
            Vec2::ZERO,
            f32::NAN,
            0.25,
            16.0
        ));
    }

    #[test]
    fn grid_rating_badge_paints_one_star_per_rating_and_clamps_to_five() {
        fn painted_star_count(rating: u8) -> usize {
            let context = egui::Context::default();
            let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                let img_rect = Rect::from_min_size(ui.min_rect().min, Vec2::new(200.0, 120.0));
                paint_grid_rating_badge(ui.painter(), img_rect, rating);
            });
            let count = output
                .shapes
                .iter()
                .filter(|shape| {
                    matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.indices.len() == 30)
                })
                .count();
            output.textures_delta.clear();
            count
        }

        assert_eq!(painted_star_count(3), 3);
        assert_eq!(painted_star_count(8), 5);
    }

    #[test]
    fn grid_rating_badge_is_not_painted_for_unrated_images() {
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            let img_rect = Rect::from_min_size(ui.min_rect().min, Vec2::new(200.0, 120.0));
            paint_grid_rating_badge(ui.painter(), img_rect, 0);
        });
        let star_count = output
            .shapes
            .iter()
            .filter(
                |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.indices.len() == 30),
            )
            .count();

        output.textures_delta.clear();
        assert_eq!(star_count, 0);
    }
}
