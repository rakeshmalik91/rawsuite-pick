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
        let mut clicked_modifiers = egui::Modifiers::NONE;
        let mut double_clicked_path: Option<PathBuf> = None;
        let mut toggle_stack: Option<rawsuite_pick_core::GroupId> = None;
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
                        ui.scroll_to_rect_animation(
                            sel_rect.expand(36.0),
                            Some(egui::Align::Center),
                            egui::style::ScrollAnimation::none(),
                        );
                        self.scroll_filmstrip_to_selected = false;
                    }

                    let first_vis =
                        ((viewport.min.x / step_w).floor() as isize - 3).max(0) as usize;
                    let last_vis = ((viewport.max.x / step_w).ceil() as usize + 4)
                        .min(total.saturating_sub(1));
                    self.pipeline
                        .update_visible_thumb_range(first_vis, last_vis);

                    // Paint enclosing boxes for any expanded stacks in the visible filmstrip range.
                    if self.tabs[self.active_tab_idx].stack_groups
                        && !self.tabs[self.active_tab_idx].expanded_stacks.is_empty()
                    {
                        let tab_ref = &self.tabs[self.active_tab_idx];
                        if let Some(g) = &tab_ref.grouping_result {
                            let mut run_gid: Option<rawsuite_pick_core::GroupId> = None;
                            let mut run_start = first_vis;
                            for vp in first_vis..=(last_vis + 1) {
                                let cur_gid = if vp <= last_vis {
                                    let e_idx = tab_ref.visible_indices[vp];
                                    let p = &tab_ref.all_entries[e_idx].path;
                                    g.assignments
                                        .get(p)
                                        .map(|a| a.group_id)
                                        .filter(|gid| tab_ref.expanded_stacks.contains(gid))
                                } else {
                                    None
                                };
                                if cur_gid != run_gid {
                                    if let Some(gid) = run_gid {
                                        let r0 = filmstrip_card_rect(
                                            strip_rect.min,
                                            run_start,
                                            card_w,
                                            card_h,
                                            spacing,
                                        );
                                        let r1 = filmstrip_card_rect(
                                            strip_rect.min,
                                            vp - 1,
                                            card_w,
                                            card_h,
                                            spacing,
                                        );
                                        let box_rect = Rect::from_min_max(
                                            Pos2::new(r0.min.x - 3.0, r0.min.y - 1.0),
                                            Pos2::new(r1.max.x + 3.0, r1.max.y + 1.0),
                                        );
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
                                        ui.painter().text(
                                            Pos2::new(box_rect.min.x + 6.0, box_rect.min.y + 3.0),
                                            egui::Align2::LEFT_TOP,
                                            gid.to_string(),
                                            FontId::proportional(9.0),
                                            Color32::from_rgb(56, 189, 248),
                                        );
                                    }
                                    run_gid = cur_gid;
                                    run_start = vp;
                                }
                            }
                        }
                    }

                    for vis_pos in first_vis..=last_vis {
                        let entry_idx = self.tabs[self.active_tab_idx].visible_indices[vis_pos];
                        let entry = &self.tabs[self.active_tab_idx].all_entries[entry_idx];
                        let raw_card_rect =
                            filmstrip_card_rect(strip_rect.min, vis_pos, card_w, card_h, spacing);
                        let in_expanded_box = self.tabs[self.active_tab_idx].stack_groups
                            && self.tabs[self.active_tab_idx]
                                .grouping_result
                                .as_ref()
                                .and_then(|g| g.assignments.get(&entry.path))
                                .is_some_and(|a| {
                                    self.tabs[self.active_tab_idx]
                                        .expanded_stacks
                                        .contains(&a.group_id)
                                });
                        let card_rect = if in_expanded_box {
                            raw_card_rect
                                .shrink2(Vec2::new(2.0, 5.0))
                                .translate(Vec2::new(0.0, 3.0))
                        } else {
                            raw_card_rect
                        };

                        let is_selected = self.tabs[self.active_tab_idx]
                            .is_path_selected(&entry.path, vis_pos);
                        let resp = ui.interact(
                            card_rect,
                            egui::Id::unique((
                                "film_card",
                                self.tabs[self.active_tab_idx].id,
                                &entry.path,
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
                            clicked_modifiers = ui.input(|i| i.modifiers);
                        }
                        if resp.double_clicked() {
                            clicked_pos = Some(vis_pos);
                            clicked_modifiers = egui::Modifiers::NONE;
                            double_clicked_path = Some(entry.path.clone());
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
                        let recent_move_folders = self.profile.recent_move_folders.clone();
                        let recent_copy_folders = self.profile.recent_copy_folders.clone();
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
                        let border_color = if is_selected || is_stack_collapsed {
                            Color32::from_rgb(56, 189, 248)
                        } else {
                            match entry.flag {
                                CullFlag::Picked => Color32::from_rgb(16, 185, 129),
                                CullFlag::Rejected => Color32::from_rgb(239, 68, 68),
                                CullFlag::Unmarked => Color32::from_rgb(40, 50, 68),
                            }
                        };
                        if is_stack_collapsed {
                            for (idx_layer, offset) in
                                [Vec2::new(5.5, -4.5), Vec2::new(2.5, -2.0)]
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
                                    CornerRadius::same(6),
                                    Color32::from_rgb(38, 52, 74),
                                );
                                ui.painter().rect_stroke(
                                    card_rect.translate(offset),
                                    CornerRadius::same(6),
                                    Stroke::new(1.5, stroke_col),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }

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
                            paint_video_thumb_badge(ui.painter(), thumb_area, &self.icons);
                        }

                        if entry.flag != CullFlag::Unmarked {
                            let (badge_icon, badge_bg) = match entry.flag {
                                CullFlag::Picked => ("check", Color32::from_rgb(16, 185, 129)),
                                CullFlag::Rejected => ("x", Color32::from_rgb(239, 68, 68)),
                                CullFlag::Unmarked => ("", Color32::TRANSPARENT),
                            };
                            let badge_rect = Rect::from_min_size(
                                thumb_area.min + Vec2::splat(3.0),
                                Vec2::splat(16.0),
                            );
                            ui.painter()
                                .rect_filled(badge_rect, CornerRadius::same(4), badge_bg);
                            if !badge_icon.is_empty() {
                                self.icons.paint(
                                    ui.painter(),
                                    badge_icon,
                                    Rect::from_center_size(
                                        badge_rect.center(),
                                        Vec2::splat(11.0),
                                    ),
                                    Color32::WHITE,
                                );
                            }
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
                        } else if let Some((assign, group_size)) = stack_info {
                            let tab_ref = &self.tabs[self.active_tab_idx];
                            let is_expanded = tab_ref.expanded_stacks.contains(&assign.group_id);
                            let (badge_txt, badge_w, hover_txt) = if tab_ref.stack_groups {
                                if !is_expanded {
                                    (
                                        format!("{group_size}",),
                                        48.0,
                                        format!("Expand {} stack ({group_size} frames)", assign.group_id),
                                    )
                                } else {
                                    (
                                        format!("{} #{}", assign.group_id, assign.rank),
                                        52.0,
                                        format!("Collapse {} stack", assign.group_id),
                                    )
                                }
                            } else {
                                (
                                    format!("{} #{}", assign.group_id, assign.rank),
                                    42.0,
                                    format!("{} rank #{}", assign.group_id, assign.rank),
                                )
                            };
                            let badge_bg = if assign.is_best {
                                Color32::from_rgba_unmultiplied(16, 185, 129, 235)
                            } else {
                                Color32::from_rgba_unmultiplied(71, 85, 105, 230)
                            };
                            let grp_rect = Rect::from_min_size(
                                Pos2::new(thumb_area.min.x + 3.0, thumb_area.max.y - 18.0),
                                Vec2::new(badge_w, 15.0),
                            );
                            if tab_ref.stack_groups {
                                let btn_resp = ui
                                    .interact(
                                        grp_rect,
                                        egui::Id::unique(("film_stack_btn", tab_ref.id, entry.id)),
                                        Sense::click(),
                                    )
                                    .on_hover_text(hover_txt);
                                let bg = if btn_resp.hovered() {
                                    Color32::from_rgb(56, 189, 248)
                                } else {
                                    badge_bg
                                };
                                ui.painter().rect_filled(grp_rect, CornerRadius::same(3), bg);
                                if btn_resp.clicked() {
                                    toggle_stack = Some(assign.group_id);
                                    if clicked_pos == Some(vis_pos) {
                                        clicked_pos = None;
                                    }
                                    double_clicked_path = None;
                                }
                            } else {
                                ui.painter()
                                    .rect_filled(grp_rect, CornerRadius::same(3), badge_bg);
                            }
                            let font = FontId::proportional(9.5);
                            if tab_ref.stack_groups && !is_expanded {
                                self.icons.paint(
                                    ui.painter(),
                                    "layers",
                                    Rect::from_min_size(
                                        grp_rect.min + Vec2::new(4.0, 1.5),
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
                                        grp_rect.max - Vec2::new(15.0, 12.0),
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

                        let font = FontId::proportional(10.5);
                        let stars_w = if entry.rating > 0 {
                            entry.rating as f32 * 9.0 + 6.0
                        } else {
                            0.0
                        };
                        let label_max_w = (card_rect.width() - 10.0 - stars_w).max(24.0);
                        let label = fit_text_middle(ui.painter(), &entry.file_name, &font, label_max_w);
                        ui.painter().text(
                            Pos2::new(card_rect.min.x + 5.0, card_rect.max.y - 11.0),
                            egui::Align2::LEFT_CENTER,
                            label,
                            font,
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
                            Stroke::new(
                                if is_selected {
                                    2.5
                                } else if is_stack_collapsed {
                                    1.8
                                } else {
                                    1.0
                                },
                                border_color,
                            ),
                            egui::StrokeKind::Inside,
                        );
                    }
                });
        });

        if !missing_enqueue.is_empty() {
            self.pipeline
                .enqueue_thumbnails(self.thumb_epoch, &missing_enqueue);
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
            self.select_pos_with_modifiers(pos, clicked_modifiers, false);
        }
        if let Some(path) = double_clicked_path {
            self.open_in_configured_double_click_app(&path);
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
                egui::Area::new(egui::Id::unique("pick_thumb_drag_preview"))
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
}
