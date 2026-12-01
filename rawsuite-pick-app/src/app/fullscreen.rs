use super::*;

#[derive(Default)]
pub(super) struct FullscreenPanelState {
    pub folders_open: bool,
    pub inspector_open: bool,
    pub filmstrip_open: bool,
    pub tabs_open: bool,
}

impl RawSuitePickApp {
    pub(super) fn render_fullscreen_overlays(&mut self, ctx: &egui::Context) {
        self.render_fullscreen_controls(ctx);
        self.render_fullscreen_panels(ctx);
    }

    fn render_fullscreen_controls(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("pick_fullscreen_top_controls"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 10.0))
            .show(ctx, |ui| {
                ui.set_max_width((ctx.content_rect().width() - 20.0).max(280.0));
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 16, 25, 238))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(56, 70, 92)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let selected_pos = self.tab().selected_visible_pos;
                            let visible_len = self.tab().visible_indices.len();
                            if touch_button(ui, "‹ Prev", selected_pos > 0).clicked() {
                                self.step_selection(-1);
                            }
                            if touch_button(ui, "Next ›", selected_pos + 1 < visible_len).clicked()
                            {
                                self.step_selection(1);
                            }

                            let fit_label = if self.fit_mode { "100%" } else { "Fit" };
                            if touch_button(ui, fit_label, true).clicked() {
                                if self.fit_mode {
                                    self.toggle_100_percent_zoom(self.last_viewport_size);
                                } else {
                                    self.reset_viewport_zoom();
                                    self.trigger_current_decode();
                                }
                            }

                            if touch_button(ui, "Loupe", true).clicked() {
                                self.view_mode = ViewMode::Loupe;
                            }
                            if touch_button(ui, "Grid", true).clicked() {
                                self.view_mode = ViewMode::Grid;
                            }
                            if touch_button(ui, "Compare", true).clicked() {
                                if self.pinned_compare_path.is_none() {
                                    if let Some(selected) = self.tab().selected_entry().cloned() {
                                        self.pin_compare_image(
                                            selected.path,
                                            selected.exif.focus_point,
                                        );
                                    }
                                }
                                self.view_mode = ViewMode::Compare;
                            }

                            toggle_panel_button(
                                ui,
                                "Folders",
                                &mut self.fullscreen_panels.folders_open,
                            );
                            toggle_panel_button(
                                ui,
                                "Info",
                                &mut self.fullscreen_panels.inspector_open,
                            );
                            toggle_panel_button(
                                ui,
                                "Strip",
                                &mut self.fullscreen_panels.filmstrip_open,
                            );
                            toggle_panel_button(ui, "Tabs", &mut self.fullscreen_panels.tabs_open);
                            if touch_button(ui, "Exit", true).clicked() {
                                self.set_fullscreen(ctx, false);
                            }

                            let selected = self.tab().selected_entry();
                            let count = self.tab().visible_indices.len();
                            if let Some(entry) = selected {
                                ui.label(
                                    RichText::new(format!(
                                        "{} / {} · {}",
                                        self.tab().selected_visible_pos + 1,
                                        count,
                                        entry.file_name
                                    ))
                                    .size(15.0)
                                    .strong(),
                                );
                            } else {
                                ui.label(RichText::new("No image selected").size(15.0));
                            }
                        });
                    });
            });

        egui::Area::new(egui::Id::unique("pick_fullscreen_rating_controls"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -12.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 16, 25, 238))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(56, 70, 92)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let selected = self.tab().selected_entry().cloned();
                            let has_selection = selected.is_some();
                            let flag = selected
                                .as_ref()
                                .map(|entry| entry.flag)
                                .unwrap_or(CullFlag::Unmarked);
                            let rating = selected.as_ref().map(|entry| entry.rating).unwrap_or(0);

                            for (label, value, color) in [
                                ("✓ Pick", CullFlag::Picked, Color32::from_rgb(16, 185, 129)),
                                (
                                    "○ Clear",
                                    CullFlag::Unmarked,
                                    Color32::from_rgb(71, 85, 105),
                                ),
                                (
                                    "✕ Reject",
                                    CullFlag::Rejected,
                                    Color32::from_rgb(220, 38, 38),
                                ),
                            ] {
                                let button =
                                    egui::Button::new(RichText::new(label).size(17.0).strong())
                                        .fill(if flag == value {
                                            color
                                        } else {
                                            Color32::from_rgb(30, 41, 59)
                                        })
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(104.0, 58.0));
                                if ui.add_enabled(has_selection, button).clicked() {
                                    self.set_current_flag(value);
                                }
                            }

                            ui.separator();
                            for value in 0..=5 {
                                let label = if value == 0 {
                                    "0".to_string()
                                } else {
                                    format!("{value}★")
                                };
                                let button =
                                    egui::Button::new(RichText::new(label).size(17.0).strong())
                                        .fill(if rating == value {
                                            Color32::from_rgb(161, 98, 7)
                                        } else {
                                            Color32::from_rgb(30, 41, 59)
                                        })
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(58.0, 58.0));
                                if ui.add_enabled(has_selection, button).clicked() {
                                    self.set_current_rating(value);
                                }
                            }
                        });
                    });
            });
    }

    fn render_fullscreen_panels(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let left = screen.left() + 16.0;
        let right = (screen.right() - 330.0).max(left);
        let bottom = (screen.bottom() - 250.0).max(screen.top() + 80.0);
        let tabs_left = (screen.center().x - 210.0).max(left);

        let mut folders_open = self.fullscreen_panels.folders_open;
        egui::Window::new("Folders")
            .id(egui::Id::unique("pick_fullscreen_folders"))
            .default_pos(Pos2::new(left, screen.top() + 82.0))
            .default_size(Vec2::new(290.0, 460.0))
            .resizable(true)
            .movable(true)
            .open(&mut folders_open)
            .show(ctx, |ui| self.render_folder_tree_panel(ui, ctx));
        self.fullscreen_panels.folders_open = folders_open;

        let mut inspector_open = self.fullscreen_panels.inspector_open;
        egui::Window::new("Inspector")
            .id(egui::Id::unique("pick_fullscreen_inspector"))
            .default_pos(Pos2::new(right, screen.top() + 82.0))
            .default_size(Vec2::new(310.0, 500.0))
            .resizable(true)
            .movable(true)
            .open(&mut inspector_open)
            .show(ctx, |ui| self.render_right_inspector(ui));
        self.fullscreen_panels.inspector_open = inspector_open;

        let mut filmstrip_open = self.fullscreen_panels.filmstrip_open;
        egui::Window::new("Filmstrip")
            .id(egui::Id::unique("pick_fullscreen_filmstrip"))
            .default_pos(Pos2::new(left, bottom))
            .default_size(Vec2::new((screen.width() * 0.6).clamp(320.0, 900.0), 220.0))
            .resizable(true)
            .movable(true)
            .open(&mut filmstrip_open)
            .show(ctx, |ui| self.render_filmstrip(ui));
        self.fullscreen_panels.filmstrip_open = filmstrip_open;

        let mut tabs_open = self.fullscreen_panels.tabs_open;
        egui::Window::new("Workspaces")
            .id(egui::Id::unique("pick_fullscreen_tabs"))
            .default_pos(Pos2::new(tabs_left, screen.top() + 82.0))
            .default_size(Vec2::new(420.0, 120.0))
            .resizable(true)
            .movable(true)
            .open(&mut tabs_open)
            .show(ctx, |ui| self.render_tab_bar(ui, ctx));
        self.fullscreen_panels.tabs_open = tabs_open;
    }
}

fn touch_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(16.0).strong())
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(82.0, 56.0)),
    )
}

fn toggle_panel_button(ui: &mut egui::Ui, label: &str, open: &mut bool) {
    let response = ui.add_sized(
        Vec2::new(82.0, 56.0),
        egui::Button::new(RichText::new(label).size(16.0).strong())
            .selected(*open)
            .corner_radius(CornerRadius::same(10)),
    );
    if response.clicked() {
        *open = !*open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_panel_windows_start_hidden() {
        let panels = FullscreenPanelState::default();
        assert!(!panels.folders_open);
        assert!(!panels.inspector_open);
        assert!(!panels.filmstrip_open);
        assert!(!panels.tabs_open);
    }
}
