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

        if self.view_mode == ViewMode::MultiCompare {
            self.render_multi_compare_canvas(ui, avail_rect);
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
            let pane_size = Vec2::new((avail_rect.width() * 0.5).max(1.0), avail_rect.height());
            if let Some(frame) = self.current_frame.clone().or_else(|| self.compare_frame.clone()) {
                self.render_zoom_minimap(ui, avail_rect, pane_size, &frame);
            }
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
        let frame_for_minimap = self.current_frame.clone();
        self.render_single_gpu_canvas(
            ui,
            0,
            avail_rect,
            self.current_frame.clone(),
            current_title,
            current_fp,
        );
        if let Some(frame) = frame_for_minimap {
            self.render_zoom_minimap(ui, avail_rect, avail_rect.size(), &frame);
        }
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

        let is_active_video_slot = frame_opt
            .as_ref()
            .is_some_and(|f| self.active_video_path.as_ref() == Some(&f.path));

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

                if is_preview_fallback && self.main_is_loading {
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

        if self.active_video_path.is_some() && is_active_video_slot {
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

    fn render_multi_compare_canvas(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let bar_h = 34.0;
        let bar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (rect.min.y + bar_h).min(rect.max.y)));
        let canvas_rect = Rect::from_min_max(
            Pos2::new(rect.min.x, (rect.min.y + bar_h + 2.0).min(rect.max.y)),
            rect.max,
        );

        let mut remove_pin: Option<PathBuf> = None;
        let mut add_current = false;
        let mut clear_all = false;

        let current_sel = self.tab().selected_entry().cloned();
        let can_add_current = current_sel.as_ref().is_some_and(|e| {
            self.multi_compare_pins.len() < MAX_MULTI_COMPARE
                && !self.multi_compare_pins.iter().any(|(p, _)| p == &e.path)
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(bar_rect), |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(16, 20, 30))
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Multi-Compare ({}/{})",
                                self.multi_compare_pins.len(),
                                MAX_MULTI_COMPARE
                            ))
                            .strong()
                            .size(12.5)
                            .color(Color32::from_rgb(226, 232, 240)),
                        );
                        ui.separator();
                        if ui
                            .add_enabled(
                                can_add_current,
                                egui::Button::new("+ Pin Current [Shift+S]").small(),
                            )
                            .clicked()
                        {
                            add_current = true;
                        }
                        if ui
                            .add_enabled(
                                !self.multi_compare_pins.is_empty(),
                                egui::Button::new("Clear Pins").small(),
                            )
                            .clicked()
                        {
                            clear_all = true;
                        }
                        ui.separator();
                        for (idx, (pin_path, _)) in self.multi_compare_pins.iter().enumerate() {
                            let name = pin_path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| format!("Pin {}", idx + 1));
                            if ui
                                .button((
                                    self.icons.image("x", 12.0, Color32::from_rgb(248, 113, 113)),
                                    format!(" {}: {}", idx + 1, name),
                                ))
                                .on_hover_text("Unpin from Multi-Compare")
                                .clicked()
                            {
                                remove_pin = Some(pin_path.clone());
                            }
                        }
                    });
                });
        });

        if add_current && let Some(sel) = current_sel {
            self.add_multi_compare_pin(sel.path, sel.exif.focus_point);
        }
        if let Some(p) = remove_pin {
            self.remove_multi_compare_pin(&p);
        }
        if clear_all {
            self.clear_multi_compare_pins();
        }

        // Collect up to 5 slots: pinned images first, plus live selection if room remains.
        let mut slots: Vec<(Option<DecodedFrame>, String, Option<FocusPoint>)> =
            Vec::with_capacity(MAX_MULTI_COMPARE);
        for (idx, (pin_path, pin_focus)) in self.multi_compare_pins.iter().enumerate() {
            let name = pin_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("Image {}", idx + 1));
            let frame = self.multi_compare_frames.get(pin_path).cloned();
            slots.push((frame, format!("PIN {} · {}", idx + 1, name), *pin_focus));
        }
        if slots.len() < MAX_MULTI_COMPARE
            && let Some(sel) = self.tab().selected_entry().cloned()
            && !self.multi_compare_pins.iter().any(|(p, _)| p == &sel.path)
        {
            slots.push((
                self.current_frame.clone(),
                format!("LIVE · {}", sel.file_name),
                sel.exif.focus_point,
            ));
        }

        if slots.is_empty() {
            ui.painter().rect_filled(
                canvas_rect,
                CornerRadius::ZERO,
                Color32::from_rgb(12, 15, 22),
            );
            ui.painter().text(
                canvas_rect.center(),
                egui::Align2::CENTER_CENTER,
                "Select or pin up to 5 photos with Shift+S to compare",
                FontId::proportional(14.0),
                Color32::from_rgb(148, 163, 184),
            );
            return;
        }

        let needed_splits = slots.len().saturating_sub(1);
        if self.multi_compare_splits.len() != needed_splits {
            self.multi_compare_splits = default_multi_compare_splits(slots.len());
        }
        self.last_viewport_size = canvas_rect.size();

        // Allocate canvas interaction first so slider handles on top take drag priority.
        let resp = ui.allocate_rect(canvas_rect, Sense::click_and_drag());
        let mut any_slider_hovered = false;
        let mut any_slider_dragged = false;
        for idx in 0..self.multi_compare_splits.len() {
            let split_x = canvas_rect.left() + canvas_rect.width() * self.multi_compare_splits[idx];
            let handle_hit = Rect::from_center_size(
                Pos2::new(split_x, canvas_rect.center().y),
                Vec2::new(26.0, canvas_rect.height().max(40.0)),
            );
            let slider_resp = ui.interact(
                handle_hit,
                ui.scope_id().with(("multi_compare_slider", idx)),
                Sense::drag(),
            );
            if slider_resp.hovered() || slider_resp.dragged() {
                any_slider_hovered = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if slider_resp.dragged() {
                any_slider_dragged = true;
                if let Some(pos) = slider_resp.interact_pointer_pos()
                    && canvas_rect.width() > 1.0
                {
                    let norm_x = (pos.x - canvas_rect.left()) / canvas_rect.width();
                    clamp_multi_compare_split(&mut self.multi_compare_splits, idx, norm_x, 0.04);
                }
            }
        }

        let hovered_any = resp.hovered() || any_slider_hovered;
        let pinch = ui
            .input(|i| i.multi_touch())
            .filter(|touch| hovered_any && canvas_rect.contains(touch.center_pos));
        if let Some(touch) = pinch {
            let anchor = (touch.center_pos - canvas_rect.center())
                / canvas_rect.size().max(Vec2::splat(1.0));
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
                    let rel = (pointer - canvas_rect.center())
                        / canvas_rect.size().max(Vec2::splat(1.0));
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
        if pinch.is_none() && !any_slider_dragged {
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
                    let delta = resp.drag_delta() / canvas_rect.size().max(Vec2::splat(1.0));
                    self.pan_norm += delta;
                }
            }
            if resp.double_clicked() {
                self.toggle_100_percent_zoom(canvas_rect.size());
            }
        }

        ui.painter().rect_filled(
            canvas_rect,
            CornerRadius::ZERO,
            Color32::from_rgb(12, 15, 22),
        );

        let minimap_frame = slots.iter().find_map(|(f, _, _)| f.clone());
        let slices = multi_compare_slices(canvas_rect, &self.multi_compare_splits);
        for (slot_id, ((slice_rect, clip_x), (frame_opt, banner, focus_point))) in
            slices.into_iter().zip(slots).enumerate()
        {
            if let Some(frame) = frame_opt {
                if frame.source_kind == "Video" {
                    if let Some(texture) = &self.video_texture {
                        let image_rect = video_draw_rect(
                            canvas_rect,
                            Vec2::new(frame.width as f32, frame.height as f32),
                            self.zoom,
                            self.pan_norm,
                        );
                        ui.painter().with_clip_rect(slice_rect).image(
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
                        canvas_rect,
                        ViewportPaintCallback {
                            slot_id,
                            viewport_size: canvas_rect.size(),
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
                            &ui.painter().with_clip_rect(slice_rect),
                            canvas_rect,
                            frame.width,
                            frame.height,
                            self.zoom,
                            self.pan_norm,
                            fp,
                        );
                    }
                }
            }

            let slice_painter = ui.painter().with_clip_rect(slice_rect);
            draw_pill(
                &slice_painter,
                slice_rect.left_top() + Vec2::new(10.0, 10.0),
                egui::Align2::LEFT_TOP,
                &banner,
                Color32::from_rgba_unmultiplied(11, 15, 24, 210),
                Color32::from_rgb(226, 232, 240),
            );
        }

        // Draw divider lines and drag handles for each slider.
        let painter = ui.painter();
        for &pos in &self.multi_compare_splits {
            let split_x = canvas_rect.left() + canvas_rect.width() * pos;
            painter.line_segment(
                [
                    Pos2::new(split_x, canvas_rect.top()),
                    Pos2::new(split_x, canvas_rect.bottom()),
                ],
                Stroke::new(2.0, Color32::from_rgba_unmultiplied(248, 250, 252, 220)),
            );
            let handle_pos = Pos2::new(split_x, canvas_rect.center().y);
            painter.circle_filled(
                handle_pos,
                14.0,
                Color32::from_rgba_unmultiplied(15, 23, 42, 235),
            );
            painter.circle_stroke(
                handle_pos,
                14.0,
                Stroke::new(1.5, Color32::from_rgba_unmultiplied(248, 250, 252, 230)),
            );
            self.icons.paint(
                painter,
                "compare_slider",
                Rect::from_center_size(handle_pos, Vec2::splat(14.0)),
                Color32::WHITE,
            );
        }

        if let Some(frame) = minimap_frame {
            self.render_zoom_minimap(ui, canvas_rect, canvas_rect.size(), &frame);
        }
    }

    fn render_zoom_minimap(
        &mut self,
        ui: &mut egui::Ui,
        bounds: Rect,
        viewport_size: Vec2,
        frame: &DecodedFrame,
    ) {
        if self.zoom <= 1.02 || frame.width == 0 || frame.height == 0 {
            return;
        }
        let bottom_offset = if self.active_video_path.is_some() {
            64.0
        } else {
            14.0
        };
        if self.minimap_collapsed {
            let pill_size = Vec2::new(82.0, 24.0);
            let pill_rect = Rect::from_min_size(
                Pos2::new(
                    bounds.right() - 14.0 - pill_size.x,
                    bounds.bottom() - bottom_offset - pill_size.y,
                ),
                pill_size,
            );
            let resp = ui
                .interact(
                    pill_rect,
                    ui.scope_id().with("zoom_minimap_expand"),
                    Sense::click(),
                )
                .on_hover_text("Expand minimap");
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.minimap_collapsed = false;
            }
            let painter = ui.painter();
            painter.rect_filled(
                pill_rect,
                CornerRadius::same(6),
                Color32::from_rgba_unmultiplied(11, 15, 24, 225),
            );
            painter.rect_stroke(
                pill_rect,
                CornerRadius::same(6),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 163, 184, 140)),
                egui::StrokeKind::Inside,
            );
            painter.text(
                pill_rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}%", self.zoom * 100.0),
                FontId::proportional(10.5),
                Color32::from_rgba_unmultiplied(248, 250, 252, 230),
            );
            return;
        }
        let Some((card_rect, img_rect)) =
            compute_minimap_geometry(bounds, frame.width, frame.height, bottom_offset)
        else {
            return;
        };

        let resp = ui.interact(
            card_rect,
            ui.scope_id().with("zoom_minimap"),
            Sense::click_and_drag(),
        );
        let toggle_rect = Rect::from_min_size(
            Pos2::new(card_rect.right() - 22.0, card_rect.top() + 4.0),
            Vec2::splat(18.0),
        );
        let toggle_resp = ui
            .interact(
                toggle_rect,
                ui.scope_id().with("zoom_minimap_collapse"),
                Sense::click(),
            )
            .on_hover_text("Collapse minimap");
        if toggle_resp.hovered() || resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if toggle_resp.clicked() {
            self.minimap_collapsed = true;
            return;
        }
        if !toggle_resp.hovered()
            && (resp.clicked() || resp.dragged())
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let nx = ((pos.x - img_rect.left()) / img_rect.width().max(1.0)).clamp(0.0, 1.0);
            let ny = ((pos.y - img_rect.top()) / img_rect.height().max(1.0)).clamp(0.0, 1.0);
            self.pan_norm =
                pick_minimap_pan_for_norm(nx, ny, viewport_size, frame.width, frame.height, self.zoom);
            self.fit_mode = false;
        }

        let painter = ui.painter();
        painter.rect_filled(
            card_rect,
            CornerRadius::same(6),
            Color32::from_rgba_unmultiplied(11, 15, 24, 225),
        );
        painter.rect_stroke(
            card_rect,
            CornerRadius::same(6),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 163, 184, 140)),
            egui::StrokeKind::Inside,
        );

        if let Some(tex) = self.thumb_textures.get(&frame.path) {
            painter.image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            painter.rect_filled(img_rect, CornerRadius::same(2), Color32::from_rgb(24, 30, 44));
        }

        let (vis_min, vis_max) = pick_minimap_uv_bounds(
            viewport_size,
            frame.width,
            frame.height,
            self.zoom,
            self.pan_norm,
        );
        let vis_rect = Rect::from_min_max(
            Pos2::new(
                img_rect.left() + vis_min.x * img_rect.width(),
                img_rect.top() + vis_min.y * img_rect.height(),
            ),
            Pos2::new(
                img_rect.left() + vis_max.x * img_rect.width(),
                img_rect.top() + vis_max.y * img_rect.height(),
            ),
        );
        painter.rect_filled(
            vis_rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(56, 189, 248, 36),
        );
        painter.rect_stroke(
            vis_rect,
            CornerRadius::same(1),
            Stroke::new(1.5, Color32::from_rgb(56, 189, 248)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            img_rect.left_top() + Vec2::new(4.0, 3.0),
            egui::Align2::LEFT_TOP,
            format!("{:.0}%", self.zoom * 100.0),
            FontId::proportional(10.0),
            Color32::from_rgba_unmultiplied(248, 250, 252, 230),
        );
        painter.rect_filled(
            toggle_rect,
            CornerRadius::same(4),
            if toggle_resp.hovered() {
                Color32::from_rgba_unmultiplied(30, 41, 59, 235)
            } else {
                Color32::from_rgba_unmultiplied(15, 23, 42, 195)
            },
        );
        self.icons.paint(
            ui.painter(),
            "chevron_down",
            Rect::from_center_size(toggle_rect.center(), Vec2::splat(11.0)),
            Color32::WHITE,
        );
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

        let grid_rect = ui.available_rect_before_wrap();
        if ui.rect_contains_pointer(grid_rect)
            && let Some(factor) = grid_zoom_factor_from_input(ui.ctx())
        {
            self.profile.grid_card_width =
                apply_grid_zoom(self.profile.grid_card_width, factor);
        }

        let spacing = 12.0f32;
        let target_card_w = self
            .profile
            .grid_card_width
            .clamp(GRID_CARD_MIN_WIDTH, GRID_CARD_MAX_WIDTH);
        let mut clicked_pos = None;
        let mut clicked_modifiers = egui::Modifiers::NONE;
        let mut double_clicked = false;
        let mut toggle_stack: Option<rawsuite_pick_core::GroupId> = None;
        let mut quick_flag: Option<(usize, CullFlag)> = None;
        let mut context_action: Option<ThumbContextAction> = None;
        let mut missing_enqueue: Vec<(usize, PathBuf, String)> = Vec::new();

        let has_paste_file = self.has_pasteable_file();
        let has_active_folder = self.tab().folder.is_some();

        ui.scope(|ui| {
            configure_always_visible_scrollbar(ui.style_mut());
            let scroll = ui.spacing().scroll;
            let bar_reserve = if scroll.floating {
                0.0
            } else {
                scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin
            };
            let est_inner_w = (ui.available_width() - bar_reserve).max(1.0);
            let (cols, _est_card_w, card_h) =
                grid_layout_metrics(est_inner_w, target_card_w, spacing);
            let rows = total.div_ceil(cols);

            egui::ScrollArea::vertical()
                .id_salt(("grid_scroll", self.tab().id))
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show_rows(ui, card_h + spacing, rows, |ui, row_range| {
                    ui.spacing_mut().item_spacing.y = spacing;
                    let card_w =
                        grid_card_width_for_cols(ui.available_width().max(1.0), cols, spacing);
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
                            let has_develop = self
                                .profile
                                .rawsuite_develop_path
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
                            let move_target_count = {
                                let tab = &self.tabs[self.active_tab_idx];
                                if tab.selected_paths.contains(&entry.path) {
                                    tab.selected_paths.len().max(1)
                                } else {
                                    1
                                }
                            };
                            let recent_move_folders =
                                self.profile.recent_move_folders.clone();
                            let recent_copy_folders =
                                self.profile.recent_copy_folders.clone();
                            resp.context_menu(|ui| {
                                render_thumb_context_menu(
                                    ui,
                                    &self.icons,
                                    &self.profile.shortcuts,
                                    entry_idx,
                                    entry,
                                    has_paste_file,
                                    has_active_folder,
                                    has_develop,
                                    has_lightroom,
                                    has_gimp,
                                    move_target_count,
                                    &recent_move_folders,
                                    &recent_copy_folders,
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
                                paint_video_thumb_badge(ui.painter(), img_rect, &self.icons);
                            }

                            paint_grid_rating_badge(ui.painter(), img_rect, entry.rating);

                            if let Some((assign, group_size)) = stack_info {
                                let tab_ref = &self.tabs[self.active_tab_idx];
                                let is_expanded = tab_ref.expanded_stacks.contains(&assign.group_id);
                                let (badge_txt, badge_w, hover_txt) = if tab_ref.stack_groups {
                                    if !is_expanded {
                                        (
                                            format!("{group_size}",),
                                            62.0,
                                            format!("Expand {} stack ({group_size} frames) to look inside", assign.group_id),
                                        )
                                    } else {
                                        (
                                            format!("{} #{}", assign.group_id, assign.rank),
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
                                let font = FontId::proportional(10.0);
                                if tab_ref.stack_groups && !is_expanded {
                                    self.icons.paint(
                                        ui.painter(),
                                        "layers",
                                        Rect::from_min_size(
                                            grp_rect.min + Vec2::new(4.0, 3.0),
                                            Vec2::splat(12.0),
                                        ),
                                        Color32::WHITE,
                                    );
                                    ui.painter().text(
                                        grp_rect.min + Vec2::new(18.0, grp_rect.height() / 2.0),
                                        egui::Align2::LEFT_CENTER,
                                        group_size.to_string(),
                                        font,
                                        Color32::WHITE,
                                    );
                                } else if tab_ref.stack_groups && is_expanded {
                                    ui.painter().text(
                                        grp_rect.min + Vec2::new(4.0, grp_rect.height() / 2.0),
                                        egui::Align2::LEFT_CENTER,
                                        format!("{} #{}", assign.group_id, assign.rank),
                                        font,
                                        Color32::WHITE,
                                    );
                                    self.icons.paint(
                                        ui.painter(),
                                        "chevron_down",
                                        Rect::from_min_size(
                                            grp_rect.max - Vec2::new(16.0, 13.0),
                                            Vec2::splat(11.0),
                                        ),
                                        Color32::WHITE,
                                    );
                                } else {
                                    ui.painter().text(
                                        grp_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        &badge_txt,
                                        font,
                                        Color32::WHITE,
                                    );
                                }
                            }

                            let footer_rect = Rect::from_min_max(
                                Pos2::new(card_rect.min.x + 8.0, card_rect.max.y - 30.0),
                                card_rect.max - Vec2::new(8.0, 4.0),
                            );
                            let footer_font = FontId::proportional(11.5);
                            let label_max_w = (footer_rect.width() - 48.0).max(24.0);
                            let footer_label = fit_text_middle(
                                ui.painter(),
                                &entry.file_name,
                                &footer_font,
                                label_max_w,
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(footer_label).size(11.5));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
if ui
                                            .add(
                                                egui::Button::new(
                                                    self.icons.image("x", 12.0, Color32::WHITE),
                                                )
                                                .min_size(Vec2::new(24.0, 20.0))
                                                .corner_radius(CornerRadius::same(4)),
                                            )
                                            .clicked()
                                        {
                                            quick_flag = Some((entry_idx, CullFlag::Rejected));
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    self.icons.image("check", 12.0, Color32::WHITE),
                                                )
                                                .min_size(Vec2::new(24.0, 20.0))
                                                .corner_radius(CornerRadius::same(4)),
                                            )
                                            .clicked()
                                        {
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
                }
            });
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
            ThumbContextAction::AddMultiCompare(path, name) => {
                let focus = self
                    .tab()
                    .all_entries
                    .iter()
                    .find(|e| e.path == path)
                    .and_then(|e| e.exif.focus_point);
                if self.add_multi_compare_pin(path, focus) {
                    self.set_toast(
                        format!(
                            "Pinned {name} to Multi-Compare ({}/{})",
                            self.multi_compare_pins.len(),
                            MAX_MULTI_COMPARE
                        ),
                        false,
                    );
                } else if self.multi_compare_pins.len() >= MAX_MULTI_COMPARE {
                    self.set_toast(
                        format!("Multi-Compare is full (max {MAX_MULTI_COMPARE} images)"),
                        true,
                    );
                } else {
                    self.set_toast(format!("{name} is already in Multi-Compare"), false);
                }
            }
            ThumbContextAction::MultiCompareSelected => {
                self.open_multi_compare_from_selection();
            }
            ThumbContextAction::EditInRawSuiteDevelop(path) => {
                self.launch_rawsuite_develop(&path);
            }
            ThumbContextAction::EditInLightroom(path) => {
                self.launch_lightroom(&path);
            }
            ThumbContextAction::EditInGimp(path) => {
                self.launch_gimp(&path);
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
            // Only Browse-picked destinations are recorded in Recent folders;
            // sibling/PICKED/REJECTED/Recent picks pass `false`.
            ThumbContextAction::MoveSelectedToFolder(clicked, dest_dir) => {
                self.move_selected_to_folder(&clicked, &dest_dir, ctx, false);
            }
            ThumbContextAction::MoveSelectedToFolderBrowse(clicked) => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(parent) = clicked.parent() {
                    dialog = dialog.set_directory(parent);
                }
                if let Some(dest_dir) = dialog.pick_folder() {
                    self.move_selected_to_folder(&clicked, &dest_dir, ctx, true);
                }
            }
            ThumbContextAction::CopySelectedToFolder(clicked, dest_dir) => {
                self.copy_selected_to_folder(&clicked, &dest_dir, ctx, false);
            }
            ThumbContextAction::CopySelectedToFolderBrowse(clicked) => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(parent) = clicked.parent() {
                    dialog = dialog.set_directory(parent);
                }
                if let Some(dest_dir) = dialog.pick_folder() {
                    self.copy_selected_to_folder(&clicked, &dest_dir, ctx, true);
                }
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

const GRID_CARD_MIN_WIDTH: f32 = 110.0;
const GRID_CARD_MAX_WIDTH: f32 = 480.0;

/// Scales the target grid card width by `factor` and clamps it to the supported range.
pub(super) fn apply_grid_zoom(current_width: f32, factor: f32) -> f32 {
    if !factor.is_finite() || factor <= 0.0 {
        return current_width.clamp(GRID_CARD_MIN_WIDTH, GRID_CARD_MAX_WIDTH);
    }
    (current_width * factor).clamp(GRID_CARD_MIN_WIDTH, GRID_CARD_MAX_WIDTH)
}

/// Computes the exact card width so `cols` cards and `(cols - 1) * spacing` fill `avail_w`.
pub(super) fn grid_card_width_for_cols(avail_w: f32, cols: usize, spacing: f32) -> f32 {
    let cols = cols.max(1);
    let total_spacing = spacing * (cols.saturating_sub(1) as f32);
    ((avail_w - total_spacing) / cols as f32).max(1.0)
}

/// Computes card height for `card_w`, keeping the image area near 4:3 above the 34px footer.
pub(super) fn grid_card_height_for_width(card_w: f32) -> f32 {
    ((card_w - 12.0).max(32.0) * (148.0 / 198.0) + 40.0).round()
}

/// Chooses the column count closest to `target_card_w` and sizes cards to fill `avail_w`.
pub(super) fn grid_layout_metrics(
    avail_w: f32,
    target_card_w: f32,
    spacing: f32,
) -> (usize, f32, f32) {
    let avail_w = avail_w.max(1.0);
    let target = target_card_w.clamp(GRID_CARD_MIN_WIDTH, GRID_CARD_MAX_WIDTH);
    let cols = (((avail_w + spacing) / (target + spacing)).round() as usize).max(1);
    let card_w = grid_card_width_for_cols(avail_w, cols, spacing);
    let card_h = grid_card_height_for_width(card_w);
    (cols, card_w, card_h)
}

/// Reads a `Ctrl + scroll` (or pinch) zoom factor and clears scroll deltas so the grid does not scroll.
pub(super) fn grid_zoom_factor_from_input(ctx: &egui::Context) -> Option<f32> {
    ctx.input_mut(|i| {
        let ctrl = i.modifiers.ctrl || i.modifiers.command;
        let zd = i.zoom_delta();
        if (zd - 1.0).abs() > 0.001 {
            i.smooth_scroll_delta = Vec2::ZERO;
            Some(zd)
        } else if ctrl && i.smooth_scroll_delta.y.abs() > 0.1 {
            let dy = i.smooth_scroll_delta.y;
            i.smooth_scroll_delta.y = 0.0;
            Some((1.0 + dy * 0.0025).clamp(0.75, 1.35))
        } else {
            None
        }
    })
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

/// Returns evenly spaced initial divider positions in `(0.0, 1.0)` for `count` images (`count - 1` sliders).
fn default_multi_compare_splits(count: usize) -> Vec<f32> {
    if count <= 1 {
        return Vec::new();
    }
    (1..count).map(|i| i as f32 / count as f32).collect()
}

/// Updates slider `idx` while keeping at least `min_gap` separation from adjacent sliders and edges.
fn clamp_multi_compare_split(splits: &mut [f32], idx: usize, norm_x: f32, min_gap: f32) {
    if idx >= splits.len() {
        return;
    }
    let lo = if idx == 0 {
        min_gap
    } else {
        splits[idx - 1] + min_gap
    };
    let hi = if idx + 1 >= splits.len() {
        1.0 - min_gap
    } else {
        splits[idx + 1] - min_gap
    };
    splits[idx] = norm_x.clamp(lo.min(hi), lo.max(hi));
}

/// Computes clipped sub-rectangles and normalized `(x0, x1)` ranges for `splits.len() + 1` images.
fn multi_compare_slices(bounds: Rect, splits: &[f32]) -> Vec<(Rect, (f32, f32))> {
    let n = splits.len() + 1;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let x0 = if i == 0 { 0.0 } else { splits[i - 1] };
        let x1 = if i == splits.len() { 1.0 } else { splits[i] };
        let px0 = bounds.left() + bounds.width() * x0;
        let px1 = bounds.left() + bounds.width() * x1;
        out.push((
            Rect::from_min_max(Pos2::new(px0, bounds.top()), Pos2::new(px1, bounds.bottom())),
            (x0, x1),
        ));
    }
    out
}

/// Computes `(card_rect, img_rect)` for a bottom-right minimap inside `bounds`.
fn compute_minimap_geometry(
    bounds: Rect,
    img_w: u32,
    img_h: u32,
    bottom_offset: f32,
) -> Option<(Rect, Rect)> {
    if img_w == 0 || img_h == 0 || bounds.width() < 220.0 || bounds.height() < 160.0 {
        return None;
    }
    let max_w = 156.0_f32;
    let max_h = 108.0_f32;
    let pad = 5.0_f32;
    let scale = (max_w / img_w as f32).min(max_h / img_h as f32);
    let inner_w = (img_w as f32 * scale).max(24.0);
    let inner_h = (img_h as f32 * scale).max(24.0);
    let card_size = Vec2::new(inner_w + pad * 2.0, inner_h + pad * 2.0);
    let card_max = Pos2::new(bounds.right() - 14.0, bounds.bottom() - bottom_offset);
    let card_rect = Rect::from_min_size(card_max - card_size, card_size);
    let img_rect = card_rect.shrink(pad);
    Some((card_rect, img_rect))
}

fn pick_uv_scale(viewport_size: Vec2, img_w: u32, img_h: u32, zoom: f32) -> Vec2 {
    let vp_w = viewport_size.x.max(1.0);
    let vp_h = viewport_size.y.max(1.0);
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;
    let fit_scale = (vp_w / iw).min(vp_h / ih);
    Vec2::new((iw * fit_scale * zoom) / vp_w, (ih * fit_scale * zoom) / vp_h)
}

fn pick_minimap_uv_bounds(
    viewport_size: Vec2,
    img_w: u32,
    img_h: u32,
    zoom: f32,
    pan_norm: Vec2,
) -> (Pos2, Pos2) {
    let uv_scale = pick_uv_scale(viewport_size, img_w, img_h, zoom);
    let uv_offset = Vec2::new(
        0.5 - uv_scale.x * 0.5 + pan_norm.x,
        0.5 - uv_scale.y * 0.5 + pan_norm.y,
    );
    let x0 = ((0.0 - uv_offset.x) / uv_scale.x.max(1e-4)).clamp(0.0, 1.0);
    let x1 = ((1.0 - uv_offset.x) / uv_scale.x.max(1e-4)).clamp(0.0, 1.0);
    let y0 = ((0.0 - uv_offset.y) / uv_scale.y.max(1e-4)).clamp(0.0, 1.0);
    let y1 = ((1.0 - uv_offset.y) / uv_scale.y.max(1e-4)).clamp(0.0, 1.0);
    (Pos2::new(x0.min(x1), y0.min(y1)), Pos2::new(x0.max(x1), y0.max(y1)))
}

fn pick_minimap_pan_for_norm(
    nx: f32,
    ny: f32,
    viewport_size: Vec2,
    img_w: u32,
    img_h: u32,
    zoom: f32,
) -> Vec2 {
    let uv_scale = pick_uv_scale(viewport_size, img_w, img_h, zoom);
    Vec2::new((0.5 - nx) * uv_scale.x, (0.5 - ny) * uv_scale.y)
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

    #[test]
    fn multi_compare_sliders_cover_up_to_five_images_and_clamp_order() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0));
        assert!(default_multi_compare_splits(1).is_empty());

        let mut splits = default_multi_compare_splits(5);
        assert_eq!(splits.len(), 4);
        assert!((splits[0] - 0.2).abs() < 1e-5);
        assert!((splits[3] - 0.8).abs() < 1e-5);

        // Trying to drag slider 1 past slider 2 must clamp to leave >= 0.04 gap.
        clamp_multi_compare_split(&mut splits, 1, 0.95, 0.04);
        assert!((splits[1] - (splits[2] - 0.04)).abs() < 1e-5);

        let slices = multi_compare_slices(bounds, &splits);
        assert_eq!(slices.len(), 5);
        assert!((slices[0].1.0 - 0.0).abs() < 1e-5);
        assert!((slices[4].1.1 - 1.0).abs() < 1e-5);
        for pair in slices.windows(2) {
            assert!((pair[0].1.1 - pair[1].1.0).abs() < 1e-5);
            assert!(pair[0].0.width() > 0.0);
        }
    }

    #[test]
    fn pick_minimap_pan_centers_selected_normalized_point() {
        let vp = Vec2::new(1200.0, 800.0);
        let pan = pick_minimap_pan_for_norm(0.75, 0.25, vp, 6000, 4000, 4.0);
        let (vis_min, vis_max) = pick_minimap_uv_bounds(vp, 6000, 4000, 4.0, pan);
        let center_x = (vis_min.x + vis_max.x) * 0.5;
        let center_y = (vis_min.y + vis_max.y) * 0.5;
        assert!((center_x - 0.75).abs() < 1e-4);
        assert!((center_y - 0.25).abs() < 1e-4);

        let tiny = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        assert!(compute_minimap_geometry(tiny, 6000, 4000, 14.0).is_none());
        let big = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        assert!(compute_minimap_geometry(big, 0, 4000, 14.0).is_none());
        let (card, inner) = compute_minimap_geometry(big, 6000, 4000, 64.0).unwrap();
        assert!(big.contains_rect(card));
        assert!(card.contains_rect(inner));
    }

    #[test]
    fn multi_compare_split_defaults_and_clamp_edges() {
        assert!(default_multi_compare_splits(0).is_empty());
        assert_eq!(default_multi_compare_splits(2), vec![0.5]);
        assert_eq!(default_multi_compare_splits(3), vec![1.0 / 3.0, 2.0 / 3.0]);

        let mut splits = default_multi_compare_splits(3);
        // Out-of-range slider index is a no-op.
        clamp_multi_compare_split(&mut splits, 99, 0.9, 0.04);
        assert_eq!(splits, vec![1.0 / 3.0, 2.0 / 3.0]);

        // First slider cannot cross the left min-gap edge.
        clamp_multi_compare_split(&mut splits, 0, -1.0, 0.04);
        assert!((splits[0] - 0.04).abs() < 1e-6);
        assert!((splits[1] - 2.0 / 3.0).abs() < 1e-6, "neighbor untouched");

        // Last slider cannot cross the right min-gap edge.
        clamp_multi_compare_split(&mut splits, 1, 2.0, 0.04);
        assert!((splits[1] - 0.96).abs() < 1e-6);
    }

    #[test]
    fn multi_compare_slices_partition_pixel_bounds() {
        let bounds = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(900.0, 600.0));
        let slices = multi_compare_slices(bounds, &[0.25, 0.5, 0.75]);
        assert_eq!(slices.len(), 4);
        assert!((slices[0].0.left() - bounds.left()).abs() < 1e-4);
        assert!((slices[3].0.right() - bounds.right()).abs() < 1e-4);
        for slice in &slices {
            assert!((slice.0.top() - bounds.top()).abs() < 1e-4);
            assert!((slice.0.bottom() - bounds.bottom()).abs() < 1e-4);
            assert!((slice.0.width() - 900.0 * (slice.1.1 - slice.1.0)).abs() < 1e-3);
        }
        let total_width: f32 = slices.iter().map(|(rect, _)| rect.width()).sum();
        assert!((total_width - 900.0).abs() < 1e-3);

        // No splits -> a single full-bounds slice.
        let single = multi_compare_slices(bounds, &[]);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].1, (0.0, 1.0));
    }

    #[test]
    fn minimap_uv_bounds_stay_ordered_and_clamped_under_extreme_pan() {
        let vp = Vec2::new(1200.0, 800.0);
        for zoom in [1.0f32, 2.0, 4.0, 16.0] {
            for pan in [Vec2::ZERO, Vec2::new(10.0, -10.0), Vec2::new(-3.0, 7.0)] {
                let (min, max) = pick_minimap_uv_bounds(vp, 6000, 4000, zoom, pan);
                assert!(min.x <= max.x && min.y <= max.y, "zoom={zoom} pan={pan:?}");
                assert!((0.0..=1.0).contains(&min.x) && (0.0..=1.0).contains(&max.x));
                assert!((0.0..=1.0).contains(&min.y) && (0.0..=1.0).contains(&max.y));
            }
        }
        // At fit zoom with no pan the whole frame is visible.
        let (min, max) = pick_minimap_uv_bounds(vp, 6000, 4000, 1.0, Vec2::ZERO);
        assert!(min.x.abs() < 1e-4 && min.y.abs() < 1e-4);
        assert!((max.x - 1.0).abs() < 1e-4 && (max.y - 1.0).abs() < 1e-4);

        // Zooming in shrinks the visible span on both axes.
        let (z2min, z2max) = pick_minimap_uv_bounds(vp, 6000, 4000, 2.0, Vec2::ZERO);
        assert!(z2max.x - z2min.x < max.x - min.x);
        assert!(z2max.y - z2min.y < max.y - min.y);
    }

    #[test]
    fn minimap_geometry_anchors_bottom_right_with_padding() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        assert!(compute_minimap_geometry(bounds, 6000, 0, 14.0).is_none());
        let short = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 159.0));
        assert!(compute_minimap_geometry(short, 6000, 4000, 14.0).is_none());

        let (card, inner) = compute_minimap_geometry(bounds, 6000, 4000, 64.0).unwrap();
        assert!((card.right() - (bounds.right() - 14.0)).abs() < 1e-4);
        assert!((card.bottom() - (bounds.bottom() - 64.0)).abs() < 1e-4);
        // Inner rect is the card shrunk by the 5px padding on every side.
        assert!((inner.width() - (card.width() - 10.0)).abs() < 1e-4);
        assert!((inner.height() - (card.height() - 10.0)).abs() < 1e-4);
        // Landscape image -> landscape minimap (aspect preserved by fit).
        assert!(inner.width() > inner.height());
    }

    #[test]
    fn grid_layout_metrics_fills_available_width_without_gap() {
        let spacing = 12.0;
        for avail_w in [250.0, 640.0, 1000.0, 1180.0, 1440.0] {
            for target in [120.0, 210.0, 340.0] {
                let (cols, card_w, card_h) = grid_layout_metrics(avail_w, target, spacing);
                assert!(cols >= 1);
                let total_w = cols as f32 * card_w + (cols - 1) as f32 * spacing;
                assert!(
                    (total_w - avail_w).abs() < 1e-3,
                    "avail_w={avail_w} target={target}: total_w={total_w} left a gap"
                );
                assert!(card_h >= 60.0);
            }
        }
        // Default 210px width preserves the original 188px card height.
        assert_eq!(grid_card_height_for_width(210.0), 188.0);
    }

    #[test]
    fn apply_grid_zoom_clamps_bounds_and_ignores_invalid_factors() {
        assert!((apply_grid_zoom(210.0, 1.2) - 252.0).abs() < 1e-4);
        assert_eq!(apply_grid_zoom(450.0, 1.5), GRID_CARD_MAX_WIDTH);
        assert_eq!(apply_grid_zoom(120.0, 0.5), GRID_CARD_MIN_WIDTH);
        assert_eq!(apply_grid_zoom(210.0, f32::NAN), 210.0);
        assert_eq!(apply_grid_zoom(210.0, 0.0), 210.0);
        assert_eq!(apply_grid_zoom(210.0, -1.0), 210.0);
    }

    #[test]
    fn ctrl_scroll_zooms_grid_and_clears_scroll_delta() {
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Zoom(1.25));

        let mut zoom_factor = None;
        let mut remaining_scroll_y = 0.0;
        let mut out = ctx.run_ui(raw, |_ui| {
            zoom_factor = grid_zoom_factor_from_input(&ctx);
            remaining_scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
        });
        out.textures_delta.clear();

        let factor = zoom_factor.expect("Ctrl+wheel must produce a zoom factor");
        assert!(factor > 1.0);
        assert_eq!(remaining_scroll_y, 0.0);
    }
}
