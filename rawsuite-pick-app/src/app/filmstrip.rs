use super::*;

impl RawSuitePickApp {
    pub(super) fn render_filmstrip(&mut self, ui: &mut egui::Ui) {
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
        let has_paste_file = self.has_pasteable_file();
        let has_active_folder = self.tab().folder.is_some();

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

                    let first_vis =
                        ((viewport.min.x / step_w).floor() as isize - 3).max(0) as usize;
                    let last_vis = ((viewport.max.x / step_w).ceil() as usize + 4)
                        .min(total.saturating_sub(1));
                    self.pipeline
                        .update_visible_thumb_range(first_vis, last_vis);

                    for vis_pos in first_vis..=last_vis {
                        let entry_idx = self.tabs[self.active_tab_idx].visible_indices[vis_pos];
                        let entry = &self.tabs[self.active_tab_idx].all_entries[entry_idx];
                        let card_rect =
                            filmstrip_card_rect(strip_rect.min, vis_pos, card_w, card_h, spacing);

                        let is_selected = vis_pos == selected_pos;
                        let resp = ui.interact(
                            card_rect,
                            egui::Id::unique((
                                "film_card",
                                self.tabs[self.active_tab_idx].id,
                                entry.id,
                            )),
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
                        }
                        if resp.double_clicked() {
                            clicked_pos = Some(vis_pos);
                            double_clicked_path = Some(entry.path.clone());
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
                                thumb_area,
                                CornerRadius::same(4),
                                Color32::from_rgb(25, 32, 46),
                            );
                        }
                        if entry.is_video {
                            paint_video_thumb_badge(ui.painter(), thumb_area);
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
                                let x =
                                    card_rect.max.x - 8.0 - (entry.rating - 1 - s) as f32 * step;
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
        if let Some(drag_path) = egui::DragAndDrop::payload::<PathBuf>(ui.ctx()) {
            if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let name = drag_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file");
                egui::Area::new(egui::Id::unique("pick_thumb_drag_preview"))
                    .interactable(false)
                    .fixed_pos(pointer + Vec2::new(14.0, 14.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(RichText::new(format!("Move {name}")).size(11.5));
                        });
                    });
            }
        }
        if let Some(action) = context_action {
            self.apply_thumb_context_action(action, ui.ctx());
        }
    }
}
