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

        if self.shortcut_settings.capturing.is_some() {
            return;
        }

        if ctx.egui_wants_keyboard_input() {
            return;
        }

        use rawsuite_pick_io::keybindings::ShortcutAction;
        let input = ctx.input(|i| i.clone());
        let s = self.profile.shortcuts.clone();
        let s = &s;

        #[cfg(windows)]
        if input.events.iter().any(|e| matches!(e, egui::Event::Copy))
            || shortcuts_ui::action_pressed(s, ShortcutAction::CopyFile, &input)
        {
            self.copy_active_file_to_clipboard();
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::PasteFile, &input) {
            if let Some(folder) = self.tab().folder.clone() {
                self.paste_file_to_folder(&folder, ctx);
            }
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::OpenFolder, &input) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_in_active_tab(folder, ctx.clone());
            }
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::NewTab, &input) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.open_folder_tab(folder, true, ctx.clone());
            }
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::CloseTab, &input) {
            self.close_tab(self.active_tab_idx);
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::Export, &input) {
            self.show_export_modal = !self.show_export_modal;
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::OpenInDevelop, &input) {
            if let Some(sel) = self.tab().selected_entry().cloned() {
                self.launch_rawsuite_develop(&sel.path);
            }
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::OpenSettings, &input) {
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

        if shortcuts_ui::action_pressed(s, ShortcutAction::RefreshFolder, &input) {
            if let Some(folder) = self.tab().folder.clone() {
                let idx = self.active_tab_idx;
                self.flush_tab_session(idx);
                self.start_scan_in_tab_with_history(idx, folder, ctx.clone(), false);
            }
            return;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleHelp, &input) {
            self.show_help_modal = !self.show_help_modal;
        }
        if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleFullscreen, &input) {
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

        if shortcuts_ui::action_pressed(s, ShortcutAction::NextImageExtend, &input) {
            self.step_selection_extending(1);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::PrevImageExtend, &input) {
            self.step_selection_extending(-1);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::NextImage, &input) {
            self.step_selection(1);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::PrevImage, &input) {
            self.step_selection(-1);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::FirstImage, &input) {
            self.select_pos(0, false);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::LastImage, &input)
            && !self.tab().visible_indices.is_empty()
        {
            let last = self.tab().visible_indices.len() - 1;
            self.select_pos(last, false);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::JumpForward10, &input) {
            self.step_selection(10);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::JumpBack10, &input) {
            self.step_selection(-10);
        }

        if shortcuts_ui::action_pressed(s, ShortcutAction::SelectAll, &input) {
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

        if shortcuts_ui::action_pressed(s, ShortcutAction::Unpick, &input) {
            if self
                .tab()
                .selected_entry()
                .is_some_and(|e| e.flag == CullFlag::Picked)
            {
                self.set_current_flag(CullFlag::Unmarked);
            }
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Pick, &input) {
            self.set_current_flag(CullFlag::Picked);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Unreject, &input) {
            if self
                .tab()
                .selected_entry()
                .is_some_and(|e| e.flag == CullFlag::Rejected)
            {
                self.set_current_flag(CullFlag::Unmarked);
            }
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Reject, &input) {
            self.set_current_flag(CullFlag::Rejected);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Unmark, &input) {
            self.set_current_flag(CullFlag::Unmarked);
        }

        if shortcuts_ui::action_pressed(s, ShortcutAction::Rate0, &input) {
            self.set_current_rating(0);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Rate1, &input) {
            self.set_current_rating(1);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Rate2, &input) {
            self.set_current_rating(2);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Rate3, &input) {
            self.set_current_rating(3);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Rate4, &input) {
            self.set_current_rating(4);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::Rate5, &input) {
            self.set_current_rating(5);
        }

        if shortcuts_ui::action_pressed(s, ShortcutAction::TrashPicked, &input) {
            self.request_trash_modal(TrashBatchKind::PickedFlagged);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::TrashUnmarked, &input) {
            self.request_trash_modal(TrashBatchKind::Unmarked);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::TrashRejected, &input) {
            self.request_trash_modal(TrashBatchKind::Rejected);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::TrashCurrent, &input) {
            self.request_trash_modal(TrashBatchKind::CurrentOnly);
        }

        if shortcuts_ui::action_pressed(s, ShortcutAction::ViewGrid, &input) {
            self.view_mode = if self.view_mode == ViewMode::Grid {
                ViewMode::Loupe
            } else {
                ViewMode::Grid
            };
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ViewLoupe, &input) {
            self.view_mode = ViewMode::Loupe;
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::PinCompare, &input) {
            if let Some(sel) = self.tab().selected_entry().cloned() {
                self.pin_compare_image(sel.path, sel.exif.focus_point);
                self.set_toast(format!("Pinned {} for Compare", sel.file_name), false);
            }
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ViewCompare, &input) {
            if self.pinned_compare_path.is_none()
                && let Some(sel) = self.tab().selected_entry().cloned()
            {
                self.pin_compare_image(sel.path, sel.exif.focus_point);
            }
            self.view_mode = if self.view_mode == ViewMode::Compare {
                ViewMode::Loupe
            } else {
                ViewMode::Compare
            };
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::PinMultiCompare, &input) {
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
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ViewMultiCompare, &input) {
            if self.open_multi_compare_from_selection() {
                return;
            }
            if self.multi_compare_pins.is_empty()
                && let Some(sel) = self.tab().selected_entry().cloned()
            {
                self.add_multi_compare_pin(sel.path, sel.exif.focus_point);
            }
            self.view_mode = if self.view_mode == ViewMode::MultiCompare {
                ViewMode::Loupe
            } else {
                ViewMode::MultiCompare
            };
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleZoom, &input) {
            self.toggle_100_percent_zoom(viewport_size);
            self.set_toast(
                if self.fit_mode {
                    "Zoom: Fit"
                } else {
                    "Zoom: 1:1 (100%)"
                },
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::FitScreen, &input) {
            self.reset_viewport_zoom();
            self.trigger_current_decode();
            self.set_toast("Zoom: Fit", false);
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleFullRaw, &input) {
            self.toggle_raw_view_mode();
            self.set_toast(
                format!("RAW Mode: {}", self.profile.raw_view_mode.label()),
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleFocusPeaking, &input) {
            self.inspection.focus_peaking = !self.inspection.focus_peaking;
            self.set_toast(
                if self.inspection.focus_peaking {
                    "Focus Peaking: On"
                } else {
                    "Focus Peaking: Off"
                },
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleClipping, &input) {
            self.inspection.show_clipping = !self.inspection.show_clipping;
            self.set_toast(
                if self.inspection.show_clipping {
                    "Clipping Warning: On"
                } else {
                    "Clipping Warning: Off"
                },
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleInspector, &input) {
            let shown = if self.is_fullscreen {
                self.fullscreen_panels.inspector.open = !self.fullscreen_panels.inspector.open;
                self.profile_dirty = true;
                self.fullscreen_panels.inspector.open
            } else {
                self.show_inspector = !self.show_inspector;
                self.show_inspector
            };
            self.set_toast(
                if shown {
                    "Inspector: Shown"
                } else {
                    "Inspector: Hidden"
                },
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleFilmstrip, &input) {
            let shown = if self.is_fullscreen {
                self.fullscreen_panels.filmstrip.open = !self.fullscreen_panels.filmstrip.open;
                self.profile_dirty = true;
                self.fullscreen_panels.filmstrip.open
            } else {
                self.show_filmstrip = !self.show_filmstrip;
                self.show_filmstrip
            };
            self.set_toast(
                if shown {
                    "Filmstrip: Shown"
                } else {
                    "Filmstrip: Hidden"
                },
                false,
            );
        } else if shortcuts_ui::action_pressed(s, ShortcutAction::ToggleAutoAdvance, &input) {
            self.auto_advance = !self.auto_advance;
            self.set_toast(
                if self.auto_advance {
                    "Auto-Advance: On"
                } else {
                    "Auto-Advance: Off"
                },
                false,
            );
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
