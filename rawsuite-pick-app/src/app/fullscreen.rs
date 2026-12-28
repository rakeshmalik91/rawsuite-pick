use super::icons::Icons;
use super::*;

impl RawSuitePickApp {
    pub(super) fn render_fullscreen_overlays(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let key = fullscreen_screen_key(self.in_lan_share_pass, screen);
        let layout_switched = self.sync_fullscreen_layout_for_screen(&key);
        self.render_fullscreen_controls(ctx, layout_switched);
        self.render_fullscreen_panels(ctx, layout_switched);
        self.fullscreen_panels_by_screen
            .insert(key, self.fullscreen_panels.clone());
    }

    fn sync_fullscreen_layout_for_screen(&mut self, key: &str) -> bool {
        if self.active_fullscreen_screen_key.as_deref() == Some(key) {
            return false;
        }
        if let Some(prev_key) = self.active_fullscreen_screen_key.take() {
            self.fullscreen_panels_by_screen
                .insert(prev_key, self.fullscreen_panels.clone());
        }
        if let Some(saved) = self.fullscreen_panels_by_screen.get(key).cloned() {
            self.fullscreen_panels = saved;
        }
        self.active_fullscreen_screen_key = Some(key.to_string());
        true
    }

    fn render_fullscreen_controls(&mut self, ctx: &egui::Context, layout_switched: bool) {
        if self.splash_logo.is_none() {
            self.splash_logo = load_rgba_texture(ctx, "rawsuite_pick_logo", APP_ICON_512);
        }
        let opacity = self.profile.fullscreen_panel_opacity;
        let overlay_alpha = fullscreen_overlay_alpha(opacity);
        let screen = ctx.content_rect();
        if self.profile.fullscreen_controls.shape
            == rawsuite_pick_io::persistence::FullscreenControlsShape::Circular
        {
            self.render_radial_fullscreen_controls(ctx);
        } else {
        let init_pos = self
            .fullscreen_panels
            .controls_pos
            .map(|pos| clamp_window_pos(pos, screen))
            .unwrap_or_else(|| {
                Pos2::new(
                    (screen.center().x - 440.0).max(screen.left() + 16.0),
                    screen.top() + 10.0,
                )
            });
        let label_text = match self.tab().selected_entry() {
            Some(entry) => format!(
                "{} / {} · {}",
                self.tab().selected_visible_pos + 1,
                self.tab().visible_indices.len(),
                entry.file_name
            ),
            None => "No image selected".to_string(),
        };
        let title = if self.fullscreen_panels.controls_collapsed {
            "Controls".to_string()
        } else {
            format!("Controls — {label_text}")
        };
        let controls_id = egui::Id::unique("pick_fullscreen_top_controls");
        let mut window = egui::Window::new(title)
            .id(controls_id)
            .frame(fullscreen_window_frame(ctx, opacity))
            .max_width((screen.width() - 20.0).max(280.0))
            .default_open(!self.fullscreen_panels.controls_collapsed)
            .collapsible(true)
            .movable(true)
            .resizable(false)
            .auto_sized();
        window = if layout_switched {
            window.current_pos(init_pos)
        } else {
            window.default_pos(init_pos)
        };
        if let Some(ir) = window.show(ctx, |ui| {
                let visuals = ui.visuals_mut();
                visuals.window_fill = with_alpha(visuals.window_fill, overlay_alpha);
                visuals.panel_fill = with_alpha(visuals.panel_fill, overlay_alpha);
                visuals.faint_bg_color = with_alpha(visuals.faint_bg_color, overlay_alpha);
                visuals.extreme_bg_color = with_alpha(visuals.extreme_bg_color, overlay_alpha);
                ui.horizontal_wrapped(|ui| {
                    if let Some(icon_tex) = &self.splash_logo {
                        ui.add(
                            egui::Image::new((icon_tex.id(), Vec2::splat(48.0)))
                                .corner_radius(CornerRadius::same(8)),
                        )
                        .on_hover_text("RawSuite: Pick");
                    }
                    let buttons = self.profile.fullscreen_controls.buttons.clone();
                    for btn in buttons {
                        let (icon_name, _label, tip, enabled, active) =
                            self.fullscreen_control_meta(btn);
                        if icon_button(ui, &self.icons, icon_name, &tip, enabled, active).clicked() {
                            self.trigger_fullscreen_control_button(ctx, btn);
                        }
                    }
                });
            })
        {
            let rect = ir.response.rect;
            self.fullscreen_panels.controls_pos = Some([rect.min.x, rect.min.y]);
            let was_collapsed = self.fullscreen_panels.controls_collapsed;
            let collapsed = ir.inner.is_none();
            self.fullscreen_panels.controls_collapsed = collapsed;
            if collapsed {
                // Re-open Controls by clicking anywhere on the collapsed title bar,
                // not just the collapse arrow — only if it was already collapsed at
                // the start of the frame so collapsing with animation_time=0 doesn't
                // immediately re-open on the same click.
                if was_collapsed && collapsed_title_bar_clicked(ctx, rect, ir.response.dragged()) {
                    expand_collapsed_window(ctx, controls_id);
                    self.fullscreen_panels.controls_collapsed = false;
                }
                egui::Area::new(egui::Id::unique("pick_fullscreen_controls_filename"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(Pos2::new(rect.left(), rect.bottom() + 4.0))
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(12, 16, 25, overlay_alpha))
                            .stroke(Stroke::new(
                                1.0,
                                Color32::from_rgba_unmultiplied(56, 70, 92, overlay_alpha),
                            ))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if let Some(icon_tex) = &self.splash_logo {
                                        ui.add(
                                            egui::Image::new((icon_tex.id(), Vec2::splat(24.0)))
                                                .corner_radius(CornerRadius::same(4)),
                                        );
                                    }
                                    ui.label(RichText::new(label_text.as_str()).size(13.0).strong());
                                });
                            });
                    });
            }
        }
        }

        let saved_pos = self
            .fullscreen_panels
            .controls_bottom
            .pos
            .map(|[x, y]| Pos2::new(x, y));
        let default_pos = saved_pos.unwrap_or_else(|| {
            let width = (screen.width() * 0.75).min(980.0);
            Pos2::new(
                (screen.center().x - width * 0.5).max(screen.left() + 8.0),
                screen.bottom() - 86.0,
            )
        });
        let size = self
            .fullscreen_panels
            .controls_bottom
            .size
            .map(|[w, h]| Vec2::new(w.max(1.0), h.max(1.0)))
            .unwrap_or_else(|| Vec2::new(980.0, 74.0));
        let clamped_pos = clamp_strip_pos(default_pos, size, screen);
        let was_clamped = saved_pos.is_some_and(|p| (p - clamped_pos).length() > 0.5);
        let area_id = egui::Id::unique("pick_fullscreen_rating_controls");
        let last_screen_id = area_id.with("last_screen");
        let screen_changed =
            ctx.data(|d| d.get_temp::<Rect>(last_screen_id)) != Some(screen);
        ctx.data_mut(|d| d.insert_temp(last_screen_id, screen));
        let mut area = egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .constrain(false)
            .movable(true);
        area = if saved_pos.is_some() && screen_changed {
            area.current_pos(clamped_pos)
        } else {
            area.default_pos(clamped_pos)
        };
        let area_response = area.show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 16, 25, overlay_alpha))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(56, 70, 92, overlay_alpha),
                    ))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let selected_pos = self.tab().selected_visible_pos;
                            let visible_len = self.tab().visible_indices.len();
                            let prev_enabled = selected_pos > 0;
                            let prev_tint = if prev_enabled {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(100, 116, 139)
                            };
                            let prev_fill = if prev_enabled {
                                Color32::from_rgb(30, 41, 59)
                            } else {
                                Color32::from_rgb(45, 58, 82)
                            };
                            let prev_button = egui::Button::new(
                                self.icons.image("arrow_left", 22.0, prev_tint),
                            )
                            .fill(prev_fill)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(58.0, 58.0));
                            let prev_tip = self.profile.shortcuts.tooltip(
                                "Previous",
                                rawsuite_pick_io::keybindings::ShortcutAction::PrevImage,
                            );
                            if ui
                                .add_enabled(prev_enabled, prev_button)
                                .on_hover_text(&prev_tip)
                                .clicked()
                            {
                                self.step_selection(-1);
                            }
                            ui.separator();

                            let selected = self.tab().selected_entry().cloned();
                            let has_selection = selected.is_some();
                            let flag = selected
                                .as_ref()
                                .map(|entry| entry.flag)
                                .unwrap_or(CullFlag::Unmarked);
                            let rating = selected.as_ref().map(|entry| entry.rating).unwrap_or(0);

                            let pick_tip = self.profile.shortcuts.tooltip(
                                "Pick",
                                rawsuite_pick_io::keybindings::ShortcutAction::Pick,
                            );
                            let clear_tip = self.profile.shortcuts.tooltip(
                                "Clear",
                                rawsuite_pick_io::keybindings::ShortcutAction::Unmark,
                            );
                            let rej_tip = self.profile.shortcuts.tooltip(
                                "Reject",
                                rawsuite_pick_io::keybindings::ShortcutAction::Reject,
                            );
                            for (icon, value, color, tip) in [
                                (
                                    "check",
                                    CullFlag::Picked,
                                    Color32::from_rgb(16, 185, 129),
                                    pick_tip.as_str(),
                                ),
                                (
                                    "circle",
                                    CullFlag::Unmarked,
                                    Color32::from_rgb(71, 85, 105),
                                    clear_tip.as_str(),
                                ),
                                (
                                    "x",
                                    CullFlag::Rejected,
                                    Color32::from_rgb(220, 38, 38),
                                    rej_tip.as_str(),
                                ),
                            ] {
                                let selected = flag == value;
                                let button = egui::Button::new(self.icons.image(
                                    icon,
                                    22.0,
                                    if selected {
                                        Color32::WHITE
                                    } else {
                                        color
                                    },
                                ))
                                .fill(if selected {
                                    color
                                } else {
                                    Color32::from_rgb(30, 41, 59)
                                })
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(58.0, 58.0));
                                if ui
                                    .add_enabled(has_selection, button)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    self.set_current_flag(value);
                                }
                            }

                            ui.separator();
                            for value in 0..=5 {
                                let selected = rating == value;
                                let tip = if value == 0 {
                                    "Clear rating [0]".to_string()
                                } else {
                                    format!("Rating {value} [{value}]")
                                };
                                let button = egui::Button::new(egui::RichText::new("").size(1.0))
                                    .fill(if selected {
                                        Color32::from_rgb(161, 98, 7)
                                    } else {
                                        Color32::from_rgb(30, 41, 59)
                                    })
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(58.0, 58.0));
                                let resp = ui
                                    .add_enabled(has_selection, button)
                                    .on_hover_text(&tip);

                                let icon = "star";
                                let icon_color = if value == 0 {
                                    if selected {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(71, 85, 105)
                                    }
                                } else if selected {
                                    Color32::from_rgb(251, 191, 36)
                                } else {
                                    Color32::from_rgb(148, 163, 184)
                                };
                                let center = resp.rect.center();
                                let icon_rect = Rect::from_center_size(
                                    center - Vec2::new(0.0, 11.0),
                                    Vec2::splat(22.0),
                                );
                                self.icons
                                    .paint(ui.painter(), icon, icon_rect, icon_color);

                                let text_color = if selected {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(226, 232, 240)
                                };
                                let galley = ui.painter().layout_no_wrap(
                                    value.to_string(),
                                    egui::FontId::proportional(17.0),
                                    text_color,
                                );
                                let text_pos = center + Vec2::new(0.0, 11.0) - galley.size() / 2.0;
                                ui.painter().galley(text_pos, galley, text_color);

                                if resp.clicked() {
                                    self.set_current_rating(value);
                                }
                            }

                            let has_develop = self
                                .profile
                                .rawsuite_develop_path
                                .as_ref()
                                .is_some_and(|p| p.is_file());
                            if has_develop {
                                ui.separator();
                                let develop_supported = selected
                                    .as_ref()
                                    .is_some_and(|e| is_supported_by_develop(&e.path));
                                let develop_button = egui::Button::new(self.icons.image("palette", 22.0, Color32::WHITE))
                                    .fill(Color32::from_rgb(30, 41, 59))
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(112.0, 58.0));
                                let resp = ui.add_enabled(develop_supported, develop_button);
                                let resp = if has_selection && !develop_supported {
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
                                    && let Some(entry) = selected.as_ref()
                                {
                                    self.launch_rawsuite_develop(&entry.path);
                                }
                            }
                            ui.separator();
                            let next_tip = self.profile.shortcuts.tooltip(
                                "Next",
                                rawsuite_pick_io::keybindings::ShortcutAction::NextImage,
                            );
                            if icon_button(
                                ui,
                                &self.icons,
                                "arrow_right",
                                &next_tip,
                                selected_pos + 1 < visible_len,
                                false,
                            )
                            .clicked()
                            {
                                self.step_selection(1);
                            }
                        });
                    });
            });

        let frame_rect = area_response.response.rect;
        let dragged = area_response.response.dragged() || area_response.response.drag_stopped();
        let strip = &mut self.fullscreen_panels.controls_bottom;
        let new_pos = [frame_rect.min.x, frame_rect.min.y];
        if (!was_clamped || dragged) && (strip.pos.is_none() || dragged) {
            if strip.pos.map(|p| p != new_pos).unwrap_or(true) {
                self.profile_dirty = true;
            }
            strip.pos = Some(new_pos);
        }
        strip.size = Some([frame_rect.width().max(1.0), frame_rect.height().max(1.0)]);
    }

    fn render_radial_fullscreen_controls(&mut self, ctx: &egui::Context) {
        use rawsuite_pick_io::persistence::FullscreenControlButton;
        let screen = ctx.content_rect();
        let opacity = self.profile.fullscreen_panel_opacity;
        let overlay_alpha = fullscreen_overlay_alpha(opacity);
        let controls_id = egui::Id::unique("pick_fullscreen_controls_radial");
        let pinned_id = controls_id.with("pinned");
        let hover_open_id = controls_id.with("hover_open");
        let dragging_id = controls_id.with("dragging_hub");
        let grab_offset_id = controls_id.with("grab_offset");

        let buttons = self.profile.fullscreen_controls.buttons.clone();
        let count = buttons.len();
        let hub_r = 34.0_f32;
        let inner_r = 46.0_f32;
        let outer_r = if count <= 8 {
            112.0
        } else {
            (112.0 + (count as f32 - 8.0) * 5.0).min(156.0)
        };
        let icon_r = (inner_r + outer_r) * 0.5;
        let hub_size = hub_r * 2.0;

        let default_center = Pos2::new(screen.left() + 80.0, screen.top() + 80.0);
        let mut center = self
            .fullscreen_panels
            .controls_pos
            .map(|[x, y]| Pos2::new(x + hub_r, y + hub_r))
            .unwrap_or(default_center);
        center.x = center.x.clamp(
            screen.left() + hub_r + 8.0,
            (screen.right() - hub_r - 8.0).max(screen.left() + hub_r + 8.0),
        );
        center.y = center.y.clamp(
            screen.top() + hub_r + 8.0,
            (screen.bottom() - hub_r - 8.0).max(screen.top() + hub_r + 8.0),
        );

        let mut pinned = ctx.data(|d| d.get_temp::<bool>(pinned_id).unwrap_or(false));
        let mut hover_open = ctx.data(|d| d.get_temp::<bool>(hover_open_id).unwrap_or(false));
        let mut dragging_hub = ctx.data(|d| d.get_temp::<bool>(dragging_id).unwrap_or(false));
        let mut grab_offset = ctx.data(|d| d.get_temp::<Vec2>(grab_offset_id).unwrap_or(Vec2::ZERO));

        let (pointer_pos, pointer_down) = ctx.input(|i| {
            (
                i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()),
                i.pointer.primary_down(),
            )
        });

        // Continue active hub drag unconditionally so fast cursor moves never drop the drag.
        if dragging_hub {
            if pointer_down {
                if let Some(p) = pointer_pos {
                    let new_cx = (p.x + grab_offset.x).clamp(
                        screen.left() + hub_r + 8.0,
                        (screen.right() - hub_r - 8.0).max(screen.left() + hub_r + 8.0),
                    );
                    let new_cy = (p.y + grab_offset.y).clamp(
                        screen.top() + hub_r + 8.0,
                        (screen.bottom() - hub_r - 8.0).max(screen.top() + hub_r + 8.0),
                    );
                    center = Pos2::new(new_cx, new_cy);
                    let new_pos = [new_cx - hub_r, new_cy - hub_r];
                    if self.fullscreen_panels.controls_pos != Some(new_pos) {
                        self.fullscreen_panels.controls_pos = Some(new_pos);
                        self.profile_dirty = true;
                    }
                }
            } else {
                dragging_hub = false;
            }
        }

        let dist_from_center = pointer_pos.map(|p| p.distance(center));
        let was_open = pinned || hover_open;

        let dial_center = Pos2::new(
            center.x.clamp(
                screen.left() + outer_r + 8.0,
                (screen.right() - outer_r - 8.0).max(screen.left() + outer_r + 8.0),
            ),
            center.y.clamp(
                screen.top() + outer_r + 8.0,
                (screen.bottom() - outer_r - 8.0).max(screen.top() + outer_r + 8.0),
            ),
        );
        let active_center = if was_open { dial_center } else { center };
        let dist_active = pointer_pos.map(|p| p.distance(active_center));

        if !dragging_hub {
            if !was_open {
                if dist_from_center.is_some_and(|d| d <= hub_r + 2.0) {
                    hover_open = true;
                }
            } else if dist_active.is_none_or(|d| d > outer_r + 12.0) {
                hover_open = false;
            }
        }

        let is_open = !dragging_hub && (pinned || hover_open);
        let render_center = if is_open { dial_center } else { center };
        let area_r = if is_open { outer_r + 6.0 } else { hub_r + 4.0 };
        let area_rect = Rect::from_center_size(render_center, Vec2::splat(area_r * 2.0));

        let mut clicked_btn: Option<FullscreenControlButton> = None;

        egui::Area::new(controls_id)
            .order(egui::Order::Foreground)
            .fixed_pos(area_rect.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(
                    Vec2::splat(area_r * 2.0),
                    egui::Sense::click_and_drag(),
                );
                let c = resp.rect.center();
                let painter = ui.painter();

                let local_pointer =
                    ui.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
                let hovered_wedge = if is_open && count > 0 {
                    local_pointer.and_then(|p| radial_wedge_index(c, p, inner_r, outer_r, count))
                } else {
                    None
                };
                let pointer_in_hub = local_pointer
                    .is_some_and(|p| p.distance(c) <= if is_open { inner_r } else { hub_r });
                let press_origin = ui.input(|i| i.pointer.press_origin());
                let press_in_hub = press_origin
                    .is_some_and(|p| p.distance(c) <= if is_open { inner_r } else { hub_r });

                if resp.drag_started() && (pointer_in_hub || press_in_hub) {
                    if let Some(p) = press_origin.or(local_pointer) {
                        grab_offset = center - p;
                    } else {
                        grab_offset = Vec2::ZERO;
                    }
                    dragging_hub = true;
                } else if resp.drag_stopped() {
                    dragging_hub = false;
                } else if !dragging_hub && resp.clicked() {
                    if let Some(idx) = hovered_wedge {
                        let btn = buttons[idx];
                        let (_, _, _, enabled, _) = self.fullscreen_control_meta(btn);
                        if enabled {
                            clicked_btn = Some(btn);
                        }
                    } else if pointer_in_hub {
                        pinned = !pinned;
                        if !pinned {
                            hover_open = false;
                        }
                    }
                }

                if is_open
                    && pinned
                    && ui.input(|i| {
                        i.pointer.primary_clicked()
                            && i.pointer
                                .interact_pos()
                                .is_some_and(|p| p.distance(c) > outer_r + 4.0)
                    })
                {
                    pinned = false;
                    hover_open = false;
                }

                if is_open && count > 0 {
                    painter.circle_filled(
                        c + Vec2::new(0.0, 2.0),
                        outer_r + 3.0,
                        Color32::from_rgba_unmultiplied(
                            0,
                            0,
                            0,
                            (overlay_alpha as f32 * 0.45) as u8,
                        ),
                    );

                    let step = std::f32::consts::TAU / count as f32;
                    let start_base = -std::f32::consts::FRAC_PI_2 - step * 0.5;
                    let gap = if count > 1 { 0.012 } else { 0.0 };
                    let ring_bg =
                        Color32::from_rgba_unmultiplied(8, 10, 14, overlay_alpha.max(220));
                    let hover_bg =
                        Color32::from_rgba_unmultiplied(30, 36, 46, overlay_alpha.max(230));
                    let active_bg =
                        Color32::from_rgba_unmultiplied(18, 28, 42, overlay_alpha.max(225));
                    let accent = Color32::from_rgb(0, 120, 212);

                    let positions = compute_circular_button_positions(count, icon_r);
                    for (i, (&btn, offset)) in buttons.iter().zip(positions.iter()).enumerate() {
                        let (icon_name, _, _, enabled, active) = self.fullscreen_control_meta(btn);
                        let is_hovered = hovered_wedge == Some(i) && enabled;
                        let a0 = start_base + step * i as f32 + gap * 0.5;
                        let a1 = start_base + step * (i + 1) as f32 - gap * 0.5;

                        let fill = if is_hovered {
                            hover_bg
                        } else if active {
                            active_bg
                        } else {
                            ring_bg
                        };
                        draw_annular_wedge(painter, c, inner_r, outer_r, a0, a1, fill);

                        if is_hovered {
                            draw_outer_arc(painter, c, outer_r - 2.25, a0, a1, 4.5, accent);
                        } else if active {
                            draw_outer_arc(painter, c, outer_r - 1.5, a0, a1, 2.5, accent);
                        }

                        let icon_pos = c + Vec2::new(offset[0], offset[1]);
                        let icon_rect = Rect::from_center_size(icon_pos, Vec2::splat(22.0));
                        let tint = if !enabled {
                            Color32::from_rgb(95, 108, 126)
                        } else if is_hovered || active {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(220, 226, 234)
                        };
                        self.icons.paint(painter, icon_name, icon_rect, tint);
                    }

                    let disc_fill =
                        Color32::from_rgba_unmultiplied(32, 34, 40, overlay_alpha.max(235));
                    painter.circle_filled(c, inner_r, disc_fill);
                    painter.circle_stroke(
                        c,
                        inner_r,
                        Stroke::new(
                            1.0,
                            Color32::from_rgba_unmultiplied(55, 62, 74, overlay_alpha.max(220)),
                        ),
                    );

                    if let Some(idx) = hovered_wedge {
                        let (_, label, tooltip, enabled, _) =
                            self.fullscreen_control_meta(buttons[idx]);
                        let text_color = if enabled {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(130, 140, 155)
                        };
                        painter.text(
                            c - Vec2::new(0.0, 6.0),
                            egui::Align2::CENTER_CENTER,
                            label,
                            egui::FontId::proportional(13.0),
                            text_color,
                        );
                        if let Some(bracket_start) = tooltip.find('[') {
                            let shortcut_str = &tooltip[bracket_start..];
                            painter.text(
                                c + Vec2::new(0.0, 11.0),
                                egui::Align2::CENTER_CENTER,
                                shortcut_str,
                                egui::FontId::proportional(10.0),
                                Color32::from_rgb(148, 163, 184),
                            );
                        }
                        if enabled {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    } else if let Some(icon_tex) = &self.splash_logo {
                        let logo_rect = Rect::from_center_size(c, Vec2::splat(46.0));
                        painter.image(
                            icon_tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                } else {
                    let disc_fill =
                        Color32::from_rgba_unmultiplied(20, 22, 28, overlay_alpha.max(220));
                    painter.circle_filled(
                        c + Vec2::new(0.0, 2.0),
                        hub_r + 1.0,
                        Color32::from_rgba_unmultiplied(
                            0,
                            0,
                            0,
                            (overlay_alpha as f32 * 0.4) as u8,
                        ),
                    );
                    painter.circle_filled(c, hub_r, disc_fill);
                    painter.circle_stroke(
                        c,
                        hub_r,
                        Stroke::new(
                            1.2,
                            Color32::from_rgba_unmultiplied(72, 82, 98, overlay_alpha.max(210)),
                        ),
                    );
                    if let Some(icon_tex) = &self.splash_logo {
                        let logo_rect = Rect::from_center_size(c, Vec2::splat(hub_size * 0.62));
                        painter.image(
                            icon_tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    if pointer_in_hub {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            });

        ctx.data_mut(|d| {
            d.insert_temp(pinned_id, pinned);
            d.insert_temp(hover_open_id, hover_open);
            d.insert_temp(dragging_id, dragging_hub);
            d.insert_temp(grab_offset_id, grab_offset);
        });

        if let Some(btn) = clicked_btn {
            self.trigger_fullscreen_control_button(ctx, btn);
        }
    }

    fn fullscreen_control_meta(
        &self,
        btn: rawsuite_pick_io::persistence::FullscreenControlButton,
    ) -> (&'static str, &'static str, String, bool, bool) {
        use rawsuite_pick_io::keybindings::ShortcutAction;
        use rawsuite_pick_io::persistence::FullscreenControlButton;
        let s = &self.profile.shortcuts;
        let selected = self.tab().selected_entry();
        let has_sel = selected.is_some();
        let selected_pos = self.tab().selected_visible_pos;
        let visible_len = self.tab().visible_indices.len();
        let flag = selected.map(|e| e.flag).unwrap_or(CullFlag::Unmarked);
        let has_develop = self
            .profile
            .rawsuite_develop_path
            .as_ref()
            .is_some_and(|p| p.is_file());
        match btn {
            FullscreenControlButton::FitToggle => (
                "maximize",
                if self.fit_mode { "100%" } else { "Fit" },
                if self.fit_mode {
                    s.tooltip("100%", ShortcutAction::ToggleZoom)
                } else {
                    s.tooltip("Fit", ShortcutAction::FitScreen)
                },
                true,
                self.fit_mode,
            ),
            FullscreenControlButton::Loupe => (
                "loupe",
                "Loupe",
                s.tooltip("Loupe", ShortcutAction::ViewLoupe),
                true,
                self.view_mode == ViewMode::Loupe,
            ),
            FullscreenControlButton::Grid => (
                "grid",
                "Grid",
                s.tooltip("Grid", ShortcutAction::ViewGrid),
                true,
                self.view_mode == ViewMode::Grid,
            ),
            FullscreenControlButton::Compare => (
                "compare",
                "Compare",
                s.tooltip("Compare", ShortcutAction::ViewCompare),
                true,
                self.view_mode == ViewMode::Compare,
            ),
            FullscreenControlButton::MultiCompare => (
                "multi_compare",
                "Multi",
                s.tooltip("Multi-Compare", ShortcutAction::ViewMultiCompare),
                true,
                self.view_mode == ViewMode::MultiCompare,
            ),
            FullscreenControlButton::Folders => (
                if self.fullscreen_panels.folders.open {
                    "folder_open"
                } else {
                    "folder"
                },
                "Folders",
                "Folders".to_string(),
                true,
                self.fullscreen_panels.folders.open,
            ),
            FullscreenControlButton::Inspector => (
                "info",
                "Inspector",
                s.tooltip("Inspector", ShortcutAction::ToggleInspector),
                true,
                self.fullscreen_panels.inspector.open,
            ),
            FullscreenControlButton::Filmstrip => (
                "filmstrip",
                "Filmstrip",
                s.tooltip("Filmstrip", ShortcutAction::ToggleFilmstrip),
                true,
                self.fullscreen_panels.filmstrip.open,
            ),
            FullscreenControlButton::Workspaces => (
                "layers",
                "Tabs",
                "Workspaces".to_string(),
                true,
                self.fullscreen_panels.tabs.open,
            ),
            FullscreenControlButton::Exit => (
                "x",
                "Exit",
                "Exit [Esc]".to_string(),
                true,
                false,
            ),
            FullscreenControlButton::Prev => (
                "arrow_left",
                "Prev",
                s.tooltip("Previous", ShortcutAction::PrevImage),
                selected_pos > 0,
                false,
            ),
            FullscreenControlButton::Next => (
                "arrow_right",
                "Next",
                s.tooltip("Next", ShortcutAction::NextImage),
                selected_pos + 1 < visible_len,
                false,
            ),
            FullscreenControlButton::Pick => (
                "check",
                "Pick",
                s.tooltip("Pick", ShortcutAction::Pick),
                has_sel,
                flag == CullFlag::Picked,
            ),
            FullscreenControlButton::Unmark => (
                "circle",
                "Clear",
                s.tooltip("Clear", ShortcutAction::Unmark),
                has_sel,
                flag == CullFlag::Unmarked,
            ),
            FullscreenControlButton::Reject => (
                "x",
                "Reject",
                s.tooltip("Reject", ShortcutAction::Reject),
                has_sel,
                flag == CullFlag::Rejected,
            ),
            FullscreenControlButton::OpenInDevelop => (
                "palette",
                "Develop",
                s.tooltip("Open in RawSuite: Develop", ShortcutAction::OpenInDevelop),
                has_develop && selected.is_some_and(|e| is_supported_by_develop(&e.path)),
                false,
            ),
            FullscreenControlButton::FullRaw => (
                "camera",
                "Full RAW",
                s.tooltip("Full RAW demosaic", ShortcutAction::ToggleFullRaw),
                true,
                self.full_raw_demosaic,
            ),
            FullscreenControlButton::FocusPeaking => (
                "focus_peak",
                "Peaking",
                s.tooltip("Focus Peaking", ShortcutAction::ToggleFocusPeaking),
                true,
                self.inspection.focus_peaking,
            ),
            FullscreenControlButton::Clipping => (
                "warning",
                "Clipping",
                s.tooltip("Clipping Overlay", ShortcutAction::ToggleClipping),
                true,
                self.inspection.show_clipping,
            ),
            FullscreenControlButton::Settings => (
                "settings",
                "Settings",
                s.tooltip("Settings", ShortcutAction::OpenSettings),
                true,
                self.show_preferences_modal,
            ),
        }
    }

    fn trigger_fullscreen_control_button(
        &mut self,
        ctx: &egui::Context,
        btn: rawsuite_pick_io::persistence::FullscreenControlButton,
    ) {
        use rawsuite_pick_io::persistence::FullscreenControlButton;
        match btn {
            FullscreenControlButton::FitToggle => {
                if self.fit_mode {
                    self.toggle_100_percent_zoom(self.last_viewport_size);
                } else {
                    self.reset_viewport_zoom();
                    self.trigger_current_decode();
                }
            }
            FullscreenControlButton::Loupe => self.view_mode = ViewMode::Loupe,
            FullscreenControlButton::Grid => self.view_mode = ViewMode::Grid,
            FullscreenControlButton::Compare => {
                if self.pinned_compare_path.is_none()
                    && let Some(selected) = self.tab().selected_entry().cloned()
                {
                    self.pin_compare_image(selected.path, selected.exif.focus_point);
                }
                self.view_mode = ViewMode::Compare;
            }
            FullscreenControlButton::MultiCompare => {
                if !self.open_multi_compare_from_selection() {
                    if self.multi_compare_pins.is_empty()
                        && let Some(selected) = self.tab().selected_entry().cloned()
                    {
                        self.add_multi_compare_pin(selected.path, selected.exif.focus_point);
                    }
                    self.view_mode = ViewMode::MultiCompare;
                }
            }
            FullscreenControlButton::Folders => {
                self.fullscreen_panels.folders.open = !self.fullscreen_panels.folders.open;
                self.profile_dirty = true;
            }
            FullscreenControlButton::Inspector => {
                self.fullscreen_panels.inspector.open = !self.fullscreen_panels.inspector.open;
                self.profile_dirty = true;
            }
            FullscreenControlButton::Filmstrip => {
                self.fullscreen_panels.filmstrip.open = !self.fullscreen_panels.filmstrip.open;
                self.profile_dirty = true;
            }
            FullscreenControlButton::Workspaces => {
                self.fullscreen_panels.tabs.open = !self.fullscreen_panels.tabs.open;
                self.profile_dirty = true;
            }
            FullscreenControlButton::Exit => self.set_fullscreen(ctx, false),
            FullscreenControlButton::Prev => self.step_selection(-1),
            FullscreenControlButton::Next => self.step_selection(1),
            FullscreenControlButton::Pick => self.set_current_flag(CullFlag::Picked),
            FullscreenControlButton::Unmark => self.set_current_flag(CullFlag::Unmarked),
            FullscreenControlButton::Reject => self.set_current_flag(CullFlag::Rejected),
            FullscreenControlButton::OpenInDevelop => {
                if let Some(sel) = self.tab().selected_entry().cloned() {
                    self.launch_rawsuite_develop(&sel.path);
                }
            }
            FullscreenControlButton::FullRaw => {
                self.full_raw_demosaic = !self.full_raw_demosaic;
                self.trigger_current_decode();
            }
            FullscreenControlButton::FocusPeaking => {
                self.inspection.focus_peaking = !self.inspection.focus_peaking;
            }
            FullscreenControlButton::Clipping => {
                self.inspection.show_clipping = !self.inspection.show_clipping;
            }
            FullscreenControlButton::Settings => {
                self.show_preferences_modal = !self.show_preferences_modal;
            }
        }
    }

    fn render_fullscreen_panels(&mut self, ctx: &egui::Context, layout_switched: bool) {
        let screen = ctx.content_rect();
        let left = screen.left() + 16.0;
        let right = (screen.right() - 330.0).max(left);
        let bottom = (screen.bottom() - 250.0).max(screen.top() + 80.0);
        let tabs_left = (screen.center().x - 210.0).max(left);
        let opacity = self.profile.fullscreen_panel_opacity;

        let mut folders_geo = self.fullscreen_panels.folders;
        show_persisted_fullscreen_window(
            ctx,
            FullscreenWindowSpec {
                id: "pick_fullscreen_folders",
                title: "Folders",
                screen,
                default_pos: Pos2::new(left, screen.top() + 82.0),
                default_size: Vec2::new(290.0, 460.0),
            },
            &mut folders_geo,
            opacity,
            layout_switched,
            |ui| self.render_folder_tree_panel(ui, ctx),
        );
        self.fullscreen_panels.folders = folders_geo;

        let mut inspector_geo = self.fullscreen_panels.inspector;
        show_persisted_fullscreen_window(
            ctx,
            FullscreenWindowSpec {
                id: "pick_fullscreen_inspector",
                title: "Inspector",
                screen,
                default_pos: Pos2::new(right, screen.top() + 82.0),
                default_size: Vec2::new(310.0, 500.0),
            },
            &mut inspector_geo,
            opacity,
            layout_switched,
            |ui| self.render_right_inspector(ui),
        );
        self.fullscreen_panels.inspector = inspector_geo;

        if self.view_mode != ViewMode::Grid {
            let mut filmstrip_geo = self.fullscreen_panels.filmstrip;
            show_persisted_fullscreen_window(
                ctx,
                FullscreenWindowSpec {
                    id: "pick_fullscreen_filmstrip",
                    title: "Filmstrip",
                    screen,
                    default_pos: Pos2::new(left, bottom),
                    default_size: Vec2::new((screen.width() * 0.6).clamp(320.0, 900.0), 220.0),
                },
                &mut filmstrip_geo,
                opacity,
                layout_switched,
                |ui| self.render_filmstrip(ui),
            );
            self.fullscreen_panels.filmstrip = filmstrip_geo;
        }

        let mut tabs_geo = self.fullscreen_panels.tabs;
        show_persisted_fullscreen_window(
            ctx,
            FullscreenWindowSpec {
                id: "pick_fullscreen_tabs",
                title: "Workspaces",
                screen,
                default_pos: Pos2::new(tabs_left, screen.top() + 82.0),
                default_size: Vec2::new(420.0, 120.0),
            },
            &mut tabs_geo,
            opacity,
            layout_switched,
            |ui| self.render_tab_bar(ui, ctx),
        );
        self.fullscreen_panels.tabs = tabs_geo;
    }
}

fn fullscreen_screen_key(is_remote: bool, screen: Rect) -> String {
    let prefix = if is_remote { "remote" } else { "desktop" };
    let w = screen.width().round().max(1.0) as u32;
    let h = screen.height().round().max(1.0) as u32;
    format!("{prefix}-{w}x{h}")
}

struct FullscreenWindowSpec<'a> {
    id: &'a str,
    title: &'a str,
    screen: Rect,
    default_pos: Pos2,
    default_size: Vec2,
}

fn clamp_window_pos(pos: [f32; 2], screen: Rect) -> Pos2 {
    Pos2::new(
        pos[0].clamp(screen.left(), (screen.right() - 80.0).max(screen.left())),
        pos[1].clamp(screen.top(), (screen.bottom() - 40.0).max(screen.top())),
    )
}

fn clamp_strip_pos(pos: Pos2, size: Vec2, screen: Rect) -> Pos2 {
    Pos2::new(
        pos.x.clamp(screen.left(), (screen.right() - size.x).max(screen.left())),
        pos.y.clamp(screen.top(), (screen.bottom() - size.y).max(screen.top())),
    )
}

fn fullscreen_overlay_alpha(opacity: f32) -> u8 {
    (opacity.clamp(0.2, 1.0) * 255.0).round() as u8
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn fullscreen_window_frame(ctx: &egui::Context, opacity: f32) -> egui::Frame {
    let mut frame = egui::Frame::window(&ctx.global_style());
    let alpha = fullscreen_overlay_alpha(opacity);
    frame.fill = with_alpha(frame.fill, alpha);
    frame.stroke.color = with_alpha(frame.stroke.color, alpha);
    frame
}

fn show_persisted_fullscreen_window(
    ctx: &egui::Context,
    spec: FullscreenWindowSpec<'_>,
    state: &mut FullscreenPanelGeometry,
    opacity: f32,
    layout_switched: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let mut open = state.open;
    let init_pos = state
        .pos
        .map(|pos| clamp_window_pos(pos, spec.screen))
        .unwrap_or(spec.default_pos);
    let init_size = state
        .size
        .map(|[w, h]| Vec2::new(w.max(120.0), h.max(80.0)))
        .unwrap_or(spec.default_size);
    let alpha = fullscreen_overlay_alpha(opacity);

    let window_id = egui::Id::unique(spec.id);
    let mut window = egui::Window::new(spec.title)
        .id(window_id)
        .frame(fullscreen_window_frame(ctx, opacity))
        .default_size(init_size)
        .default_open(!state.collapsed)
        .resizable(true)
        .movable(true)
        .open(&mut open);
    window = if layout_switched {
        window.current_pos(init_pos)
    } else {
        window.default_pos(init_pos)
    };
    if let Some(ir) = window.show(ctx, |ui| {
            let visuals = ui.visuals_mut();
            visuals.window_fill = with_alpha(visuals.window_fill, alpha);
            visuals.panel_fill = with_alpha(visuals.panel_fill, alpha);
            visuals.faint_bg_color = with_alpha(visuals.faint_bg_color, alpha);
            visuals.extreme_bg_color = with_alpha(visuals.extreme_bg_color, alpha);
            add_contents(ui);
        })
    {
        let rect = ir.response.rect;
        state.pos = Some([rect.min.x, rect.min.y]);
        let was_collapsed = state.collapsed;
        let new_collapsed = ir.inner.is_none();
        state.collapsed = new_collapsed;
        if was_collapsed
            && new_collapsed
            && collapsed_title_bar_clicked(ctx, rect, ir.response.dragged())
        {
            // Re-open the panel by clicking anywhere on the collapsed title bar,
            // not just the collapse arrow — only if it was already collapsed at
            // the start of the frame so collapsing with animation_time=0 doesn't
            // immediately re-open on the same click.
            expand_collapsed_window(ctx, window_id);
            state.collapsed = false;
        }
        if !new_collapsed && rect.height() >= 80.0 {
            state.size = Some([rect.width(), rect.height()]);
        }
    }
    state.open = open;
}

fn collapsed_title_bar_clicked(ctx: &egui::Context, rect: Rect, dragged: bool) -> bool {
    if dragged {
        return false;
    }
    ctx.input(|i| {
        i.pointer.primary_clicked()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| rect.contains(pos))
    })
}

fn expand_collapsed_window(ctx: &egui::Context, window_id: egui::Id) {
    if let Some(mut cs) = egui::containers::collapsing_header::CollapsingState::load(
        ctx,
        window_id.with("collapsing"),
    ) {
        cs.set_open(true);
        cs.store(ctx);
    }
}

fn icon_button(
    ui: &mut egui::Ui,
    icons: &Icons,
    icon: &str,
    tooltip: &str,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let tint = if active || enabled {
        Color32::WHITE
    } else {
        Color32::from_rgb(100, 116, 139)
    };
    let fill = if active {
        Color32::from_rgb(74, 108, 147)
    } else if enabled {
        Color32::from_rgb(30, 41, 59)
    } else {
        Color32::from_rgb(45, 58, 82)
    };
    let mut resp = ui.add_enabled(
        enabled,
        egui::Button::new(icons.image(icon, 22.0, tint))
            .fill(fill)
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(40.0, 40.0)),
    );
    if enabled {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
use super::*;

    #[test]
    fn fullscreen_panel_windows_start_hidden() {
        let panels = FullscreenPanelsState::default();
        assert!(!panels.folders.open);
        assert!(!panels.inspector.open);
        assert!(!panels.filmstrip.open);
        assert!(!panels.tabs.open);
    }

    #[test]
    fn clamp_window_pos_keeps_offscreen_panels_reachable() {
        let screen = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1920.0, 1080.0));
        assert_eq!(clamp_window_pos([-200.0, -50.0], screen), Pos2::new(0.0, 0.0));
        assert_eq!(
            clamp_window_pos([2500.0, 1400.0], screen),
            Pos2::new(1840.0, 1040.0)
        );
        let tiny = Rect::from_min_max(Pos2::new(10.0, 20.0), Pos2::new(50.0, 40.0));
        assert_eq!(clamp_window_pos([999.0, 999.0], tiny), Pos2::new(10.0, 20.0));
    }

    #[test]
    fn fullscreen_overlay_alpha_clamps_to_supported_range() {
        assert_eq!(fullscreen_overlay_alpha(0.0), 51);
        assert_eq!(fullscreen_overlay_alpha(0.50), 128);
        assert_eq!(fullscreen_overlay_alpha(1.0), 255);
        assert_eq!(fullscreen_overlay_alpha(1.5), 255);
    }

    #[test]
    fn collapsed_fullscreen_panel_launches_collapsed_and_keeps_expanded_size() {
        let ctx = egui::Context::default();
        let mut state = FullscreenPanelGeometry {
            open: true,
            collapsed: true,
            pos: Some([20.0, 40.0]),
            size: Some([310.0, 500.0]),
        };
        let mut body_ran = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_persisted_fullscreen_window(
                ui.ctx(),
                FullscreenWindowSpec {
                    id: "pick_test_collapsed_panel",
                    title: "Inspector",
                    screen: Rect::from_min_max(Pos2::ZERO, Pos2::new(1920.0, 1080.0)),
                    default_pos: Pos2::new(20.0, 40.0),
                    default_size: Vec2::new(310.0, 500.0),
                },
                &mut state,
                0.5,
                false,
                |_ui| {
                    body_ran = true;
                },
            );
        });
        out.textures_delta.clear();
        assert!(!body_ran, "collapsed window must launch collapsed");
        assert!(state.collapsed);
        assert_eq!(state.size, Some([310.0, 500.0]));
    }

    #[test]
    fn with_alpha_replaces_only_the_alpha_channel() {
        // egui stores premultiplied alpha, so use from_rgba_unmultiplied
        // values on both sides of every assertion.
        let color = Color32::from_rgba_unmultiplied(18, 21, 30, 255);
        assert_eq!(with_alpha(color, 255), color);
        assert_eq!(
            with_alpha(color, 128),
            Color32::from_rgba_unmultiplied(18, 21, 30, 128)
        );
        assert_eq!(with_alpha(color, 128).a(), 128);
        assert_eq!(with_alpha(egui::Color32::TRANSPARENT, 64).a(), 64);
        // Zero alpha premultiplies every channel away.
        assert_eq!(with_alpha(color, 0), Color32::from_rgba_unmultiplied(18, 21, 30, 0));
    }

    #[test]
    fn clamp_window_pos_preserves_in_range_positions() {
        let screen = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1920.0, 1080.0));
        assert_eq!(clamp_window_pos([400.0, 300.0], screen), Pos2::new(400.0, 300.0));
        // Exactly on the reachable boundary stays put.
        assert_eq!(clamp_window_pos([1840.0, 1040.0], screen), Pos2::new(1840.0, 1040.0));
        // Offset screens clamp against their own origin, not (0,0).
        let offset = Rect::from_min_max(Pos2::new(1920.0, 0.0), Pos2::new(3840.0, 1080.0));
        assert_eq!(clamp_window_pos([0.0, -10.0], offset), Pos2::new(1920.0, 0.0));
    }

    #[test]
    fn clamp_strip_pos_keeps_strip_on_screen() {
        let screen = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1920.0, 1080.0));
        let size = Vec2::new(900.0, 74.0);
        assert_eq!(
            clamp_strip_pos(Pos2::new(-50.0, -20.0), size, screen),
            Pos2::new(0.0, 0.0)
        );
        assert_eq!(
            clamp_strip_pos(Pos2::new(2500.0, 1400.0), size, screen),
            Pos2::new(1020.0, 1006.0)
        );
        let tiny = Rect::from_min_max(Pos2::new(10.0, 20.0), Pos2::new(50.0, 40.0));
        assert_eq!(
            clamp_strip_pos(Pos2::new(999.0, 999.0), size, tiny),
            Pos2::new(10.0, 20.0)
        );
    }

    #[test]
    fn radial_wedge_index_maps_angles_and_respects_ring_bounds() {
        let c = Pos2::new(100.0, 100.0);
        assert_eq!(radial_wedge_index(c, Pos2::new(100.0, 100.0), 40.0, 110.0, 4), None);
        assert_eq!(radial_wedge_index(c, Pos2::new(100.0, 220.0), 40.0, 110.0, 4), None);
        assert_eq!(radial_wedge_index(c, Pos2::new(100.0, 20.0), 40.0, 110.0, 4), Some(0));
        assert_eq!(radial_wedge_index(c, Pos2::new(180.0, 100.0), 40.0, 110.0, 4), Some(1));
        assert_eq!(radial_wedge_index(c, Pos2::new(100.0, 180.0), 40.0, 110.0, 4), Some(2));
        assert_eq!(radial_wedge_index(c, Pos2::new(20.0, 100.0), 40.0, 110.0, 4), Some(3));
    }
}

fn compute_circular_button_positions(count: usize, radius: f32) -> Vec<[f32; 2]> {
    if count == 0 {
        return Vec::new();
    }
    let start_angle = -std::f32::consts::FRAC_PI_2;
    let step = std::f32::consts::TAU / count as f32;
    (0..count)
        .map(|i| {
            let angle = start_angle + step * i as f32;
            [angle.cos() * radius, angle.sin() * radius]
        })
        .collect()
}

fn radial_wedge_index(
    center: Pos2,
    pointer: Pos2,
    inner_r: f32,
    outer_r: f32,
    count: usize,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let v = pointer - center;
    let dist = v.length();
    if dist < inner_r || dist > outer_r {
        return None;
    }
    let step = std::f32::consts::TAU / count as f32;
    let start_base = -std::f32::consts::FRAC_PI_2 - step * 0.5;
    let rel = (v.y.atan2(v.x) - start_base).rem_euclid(std::f32::consts::TAU);
    Some(((rel / step).floor() as usize).min(count - 1))
}

fn draw_annular_wedge(
    painter: &egui::Painter,
    center: Pos2,
    inner_r: f32,
    outer_r: f32,
    start_angle: f32,
    end_angle: f32,
    fill: Color32,
) {
    let segs = ((end_angle - start_angle).abs() / 0.08).ceil().max(4.0) as usize;
    let mut mesh = egui::Mesh::default();
    for i in 0..=segs {
        let t = i as f32 / segs as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        let dir = Vec2::new(a.cos(), a.sin());
        mesh.colored_vertex(center + dir * inner_r, fill);
        mesh.colored_vertex(center + dir * outer_r, fill);
        if i > 0 {
            let b = (i as u32 - 1) * 2;
            mesh.add_triangle(b, b + 1, b + 2);
            mesh.add_triangle(b + 1, b + 3, b + 2);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn draw_outer_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    width: f32,
    color: Color32,
) {
    let segs = ((end_angle - start_angle).abs() / 0.08).ceil().max(4.0) as usize;
    let pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let a = start_angle + (end_angle - start_angle) * t;
            center + Vec2::new(a.cos(), a.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
}
