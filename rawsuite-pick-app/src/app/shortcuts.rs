use super::*;

impl RawSuitePickApp {
    pub(super) fn handle_keyboard(&mut self, ctx: &egui::Context, viewport_size: Vec2) {
        if self.show_splash {
            let dismiss = ctx.input(|i| {
                i.key_pressed(egui::Key::Space)
                    || i.key_pressed(egui::Key::Enter)
                    || i.key_pressed(egui::Key::Escape)
                    || i.pointer.any_click()
            });
            if dismiss {
                self.show_splash = false;
            }
            return;
        }

        if self.pending_trash_modal.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.pending_trash_modal = None;
            }
            return;
        }

        if ctx.egui_wants_keyboard_input() {
            return;
        }

        let input = ctx.input(|i| i.clone());

        #[cfg(windows)]
        if input.events.iter().any(|e| matches!(e, egui::Event::Copy))
            || (input.modifiers.command && input.key_pressed(egui::Key::C))
        {
            self.copy_active_file_to_clipboard();
            return;
        }
        if input.modifiers.command && !input.modifiers.shift && input.key_pressed(egui::Key::V) {
            if let Some(folder) = self.tab().folder.clone() {
                self.paste_file_to_folder(&folder, ctx);
            }
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::O) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_in_active_tab(folder, ctx.clone());
            }
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::T) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_tab(folder, true, ctx.clone());
            }
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::W) {
            self.close_tab(self.active_tab_idx);
            return;
        }
        if input.modifiers.command && input.modifiers.shift && input.key_pressed(egui::Key::E) {
            self.show_export_modal = !self.show_export_modal;
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::E) {
            if let Some(sel) = self.tab().selected_entry().cloned() {
                self.launch_rawsuite_develop(&sel.path);
            }
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::Comma) {
            self.show_preferences_modal = !self.show_preferences_modal;
            return;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
            let next = if input.modifiers.shift {
                (self.active_tab_idx + self.tabs.len() - 1) % self.tabs.len()
            } else {
                (self.active_tab_idx + 1) % self.tabs.len()
            };
            self.activate_tab(next);
            return;
        }

        if input.key_pressed(egui::Key::F5) {
            if let Some(folder) = self.tab().folder.clone() {
                let idx = self.active_tab_idx;
                self.flush_tab_session(idx);
                self.start_scan_in_tab_with_history(idx, folder, ctx.clone(), false);
            }
            return;
        }
        if input.key_pressed(egui::Key::F1)
            || (input.key_pressed(egui::Key::Slash) && input.modifiers.shift)
        {
            self.show_help_modal = !self.show_help_modal;
        }
        if input.key_pressed(egui::Key::F11) {
            self.set_fullscreen(ctx, !self.is_fullscreen);
        }
        if input.key_pressed(egui::Key::Escape) {
            self.show_help_modal = false;
            self.show_preferences_modal = false;
            if self.is_fullscreen {
                self.set_fullscreen(ctx, false);
            } else if !self.fit_mode {
                self.reset_viewport_zoom();
            }
        }

        if input.key_pressed(egui::Key::ArrowRight) && input.modifiers.shift {
            self.step_selection_extending(1);
        } else if input.key_pressed(egui::Key::ArrowLeft) && input.modifiers.shift {
            self.step_selection_extending(-1);
        } else if input.key_pressed(egui::Key::ArrowRight) || input.key_pressed(egui::Key::Space) {
            self.step_selection(1);
        } else if input.key_pressed(egui::Key::ArrowLeft) {
            self.step_selection(-1);
        } else if input.key_pressed(egui::Key::Home) {
            self.select_pos(0, false);
        } else if input.key_pressed(egui::Key::End) && !self.tab().visible_indices.is_empty() {
            let last = self.tab().visible_indices.len() - 1;
            self.select_pos(last, false);
        } else if input.key_pressed(egui::Key::PageDown) {
            self.step_selection(10);
        } else if input.key_pressed(egui::Key::PageUp) {
            self.step_selection(-10);
        }

        if input.modifiers.command && input.key_pressed(egui::Key::A) {
            self.tab_mut().select_all_visible();
            let n = self.tab().selected_paths.len();
            if n > 0 {
                self.set_toast(format!("Selected {n} visible image(s)."), false);
            }
        }
        if input.key_pressed(egui::Key::Escape)
            && !self.is_fullscreen
            && self.tab().selected_paths.len() > 1
        {
            self.tab_mut().clear_multi_selection_to_current();
        }

        if input.key_pressed(egui::Key::P) {
            if input.modifiers.shift {
                if self
                    .tab()
                    .selected_entry()
                    .is_some_and(|e| e.flag == CullFlag::Picked)
                {
                    self.set_current_flag(CullFlag::Unmarked);
                }
            } else {
                self.set_current_flag(CullFlag::Picked);
            }
        } else if input.key_pressed(egui::Key::X) {
            if input.modifiers.shift {
                if self
                    .tab()
                    .selected_entry()
                    .is_some_and(|e| e.flag == CullFlag::Rejected)
                {
                    self.set_current_flag(CullFlag::Unmarked);
                }
            } else {
                self.set_current_flag(CullFlag::Rejected);
            }
        } else if input.key_pressed(egui::Key::U) {
            self.set_current_flag(CullFlag::Unmarked);
        }

        if input.key_pressed(egui::Key::Num0) {
            self.set_current_rating(0);
        } else if input.key_pressed(egui::Key::Num1) {
            self.set_current_rating(1);
        } else if input.key_pressed(egui::Key::Num2) {
            self.set_current_rating(2);
        } else if input.key_pressed(egui::Key::Num3) {
            self.set_current_rating(3);
        } else if input.key_pressed(egui::Key::Num4) {
            self.set_current_rating(4);
        } else if input.key_pressed(egui::Key::Num5) {
            self.set_current_rating(5);
        }

        if input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace) {
            if input.modifiers.command && input.modifiers.shift {
                self.request_trash_modal(TrashBatchKind::PickedFlagged);
            } else if input.modifiers.command && input.modifiers.alt {
                self.request_trash_modal(TrashBatchKind::Unmarked);
            } else if input.modifiers.command {
                self.request_trash_modal(TrashBatchKind::Rejected);
            } else {
                self.request_trash_modal(TrashBatchKind::CurrentOnly);
            }
        }

        if input.key_pressed(egui::Key::G) {
            self.view_mode = if self.view_mode == ViewMode::Grid {
                ViewMode::Loupe
            } else {
                ViewMode::Grid
            };
        } else if input.key_pressed(egui::Key::E) {
            self.view_mode = ViewMode::Loupe;
        } else if input.key_pressed(egui::Key::C) && !input.modifiers.command {
            if input.modifiers.shift {
                if let Some(sel) = self.tab().selected_entry().cloned() {
                    self.pin_compare_image(sel.path, sel.exif.focus_point);
                    self.set_toast(format!("Pinned {} for Compare", sel.file_name), false);
                }
            } else {
                if self.pinned_compare_path.is_none()
                    && let Some(sel) = self.tab().selected_entry().cloned() {
                        self.pin_compare_image(sel.path, sel.exif.focus_point);
                    }
                self.view_mode = if self.view_mode == ViewMode::Compare {
                    ViewMode::Loupe
                } else {
                    ViewMode::Compare
                };
            }
        } else if input.key_pressed(egui::Key::S) && !input.modifiers.command {
            if input.modifiers.shift {
                if let Some(sel) = self.tab().selected_entry().cloned() {
                    if self.add_multi_compare_pin(sel.path, sel.exif.focus_point) {
                        self.set_toast(
                            format!(
                                "Pinned {} to Multi-Compare ({}/{})",
                                sel.file_name,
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
                        self.set_toast(
                            format!("{} is already in Multi-Compare", sel.file_name),
                            false,
                        );
                    }
                }
            } else {
                if self.open_multi_compare_from_selection() {
                    return;
                }
                if self.multi_compare_pins.is_empty()
                    && let Some(sel) = self.tab().selected_entry().cloned() {
                        self.add_multi_compare_pin(sel.path, sel.exif.focus_point);
                    }
                self.view_mode = if self.view_mode == ViewMode::MultiCompare {
                    ViewMode::Loupe
                } else {
                    ViewMode::MultiCompare
                };
            }
        } else if input.key_pressed(egui::Key::Z) {
            self.toggle_100_percent_zoom(viewport_size);
        } else if input.key_pressed(egui::Key::F) {
            self.reset_viewport_zoom();
            self.trigger_current_decode();
        } else if input.key_pressed(egui::Key::R) {
            self.full_raw_demosaic = !self.full_raw_demosaic;
            self.trigger_current_decode();
        } else if input.key_pressed(egui::Key::K) {
            self.inspection.focus_peaking = !self.inspection.focus_peaking;
        } else if input.key_pressed(egui::Key::J) {
            self.inspection.show_clipping = !self.inspection.show_clipping;
        } else if input.key_pressed(egui::Key::I) {
            if self.is_fullscreen {
                self.fullscreen_panels.inspector.open = !self.fullscreen_panels.inspector.open;
                self.profile_dirty = true;
            } else {
                self.show_inspector = !self.show_inspector;
            }
        } else if input.key_pressed(egui::Key::B) {
            if self.is_fullscreen {
                self.fullscreen_panels.filmstrip.open = !self.fullscreen_panels.filmstrip.open;
                self.profile_dirty = true;
            } else {
                self.show_filmstrip = !self.show_filmstrip;
            }
        } else if input.key_pressed(egui::Key::A) {
            self.auto_advance = !self.auto_advance;
        }
    }

    #[cfg(windows)]
    fn copy_active_file_to_clipboard(&mut self) {
        let Some(entry) = self.tab().selected_entry().cloned() else {
            self.set_toast("No active file to copy.", true);
            return;
        };
        self.copy_file_path_to_clipboard(&entry.path);
    }
}

#[cfg(windows)]
pub(super) fn windows_clipboard_path(path: &std::path::Path) -> Option<String> {
    super::win_shell::windows_clean_path(path)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_clipboard_path_strips_extended_drive_prefix() {
        assert_eq!(
            windows_clipboard_path(std::path::Path::new(r"\\?\C:\Users\test\photo.jpg")),
            Some(r"C:\Users\test\photo.jpg".to_string())
        );
    }

    #[test]
    fn windows_clipboard_path_converts_extended_unc_prefix() {
        assert_eq!(
            windows_clipboard_path(std::path::Path::new(r"\\?\UNC\server\share\photo.jpg")),
            Some(r"\\server\share\photo.jpg".to_string())
        );
    }

    #[test]
    fn windows_clipboard_path_resolves_relative_path_to_absolute() {
        let resolved = windows_clipboard_path(std::path::Path::new("subdir\\photo.jpg"))
            .expect("relative path should resolve against cwd");
        assert!(std::path::Path::new(&resolved).is_absolute());
        assert!(resolved.ends_with("subdir\\photo.jpg"));
    }
}
