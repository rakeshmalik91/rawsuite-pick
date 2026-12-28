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
        let opacity = self.profile.fullscreen_panel_opacity;
        let overlay_alpha = fullscreen_overlay_alpha(opacity);
        let screen = ctx.content_rect();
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
        if self.splash_logo.is_none() {
            self.splash_logo = load_rgba_texture(ctx, "rawsuite_pick_logo", APP_ICON_512);
        }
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
                            use rawsuite_pick_io::keybindings::ShortcutAction;
                            let fit_tip = if self.fit_mode {
                                self.profile.shortcuts.tooltip("100%", ShortcutAction::ToggleZoom)
                            } else {
                                self.profile.shortcuts.tooltip("Fit", ShortcutAction::FitScreen)
                            };
                            if icon_button(ui, &self.icons, "maximize", &fit_tip, true, self.fit_mode).clicked() {
                                if self.fit_mode {
                                    self.toggle_100_percent_zoom(self.last_viewport_size);
                                } else {
                                    self.reset_viewport_zoom();
                                    self.trigger_current_decode();
                                }
                            }

                            let loupe_tip = self.profile.shortcuts.tooltip("Loupe", ShortcutAction::ViewLoupe);
                            if icon_button(ui, &self.icons, "loupe", &loupe_tip, true, self.view_mode == ViewMode::Loupe).clicked() {
                                self.view_mode = ViewMode::Loupe;
                            }
                            let grid_tip = self.profile.shortcuts.tooltip("Grid", ShortcutAction::ViewGrid);
                            if icon_button(ui, &self.icons, "grid", &grid_tip, true, self.view_mode == ViewMode::Grid).clicked() {
                                self.view_mode = ViewMode::Grid;
                            }
                            let cmp_tip = self.profile.shortcuts.tooltip("Compare", ShortcutAction::ViewCompare);
                            if icon_button(ui, &self.icons, "compare", &cmp_tip, true, self.view_mode == ViewMode::Compare).clicked() {
                                if self.pinned_compare_path.is_none()
                                    && let Some(selected) = self.tab().selected_entry().cloned() {
                                        self.pin_compare_image(
                                            selected.path,
                                            selected.exif.focus_point,
                                        );
                                    }
                                self.view_mode = ViewMode::Compare;
                            }
                            let multi_tip = self.profile.shortcuts.tooltip("Multi-Compare", ShortcutAction::ViewMultiCompare);
                            if icon_button(
                                ui,
                                &self.icons,
                                "multi_compare",
                                &multi_tip,
                                true,
                                self.view_mode == ViewMode::MultiCompare,
                            )
                            .clicked()
                            {
                                if !self.open_multi_compare_from_selection() {
                                    if self.multi_compare_pins.is_empty()
                                        && let Some(selected) =
                                            self.tab().selected_entry().cloned()
                                    {
                                        self.add_multi_compare_pin(
                                            selected.path,
                                            selected.exif.focus_point,
                                        );
                                    }
                                    self.view_mode = ViewMode::MultiCompare;
                                }
                            }

                            let folders_icon = if self.fullscreen_panels.folders.open {
                                "folder_open"
                            } else {
                                "folder"
                            };
                            panel_icon_button(
                                ui,
                                &self.icons,
                                folders_icon,
                                "Folders",
                                &mut self.fullscreen_panels.folders.open,
                            );
                            let insp_tip = self.profile.shortcuts.tooltip("Inspector", ShortcutAction::ToggleInspector);
                            panel_icon_button(
                                ui,
                                &self.icons,
                                "info",
                                &insp_tip,
                                &mut self.fullscreen_panels.inspector.open,
                            );
                            let film_tip = self.profile.shortcuts.tooltip("Filmstrip", ShortcutAction::ToggleFilmstrip);
                            panel_icon_button(
                                ui,
                                &self.icons,
                                "filmstrip",
                                &film_tip,
                                &mut self.fullscreen_panels.filmstrip.open,
                            );
                            panel_icon_button(
                                ui,
                                &self.icons,
                                "layers",
                                "Workspaces",
                                &mut self.fullscreen_panels.tabs.open,
                            );
                            if icon_button(ui, &self.icons, "x", "Exit [Esc]", true, false).clicked() {
                                self.set_fullscreen(ctx, false);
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

fn panel_icon_button(
    ui: &mut egui::Ui,
    icons: &Icons,
    icon: &str,
    tooltip: &str,
    open: &mut bool,
) -> bool {
    let tint = if *open {
        Color32::WHITE
    } else {
        Color32::from_rgb(226, 232, 240)
    };
    let fill = if *open {
        Color32::from_rgb(71, 85, 105)
    } else {
        Color32::from_rgb(30, 41, 59)
    };
    let mut resp = ui.add(
        egui::Button::new(icons.image(icon, 22.0, tint))
            .selected(*open)
            .fill(fill)
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(40.0, 40.0)),
    );
    resp = resp.on_hover_text(tooltip);
    if resp.clicked() {
        *open = !*open;
        true
    } else {
        false
    }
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
}
