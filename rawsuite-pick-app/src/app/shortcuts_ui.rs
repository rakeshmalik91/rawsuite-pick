//! Key matching, live capture, and Settings UI for customizable shortcuts.

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use rawsuite_pick_io::keybindings::{KeyBinding, ShortcutAction, ShortcutMap};

/// Persistent UI state for the Shortcuts Settings tab.
#[derive(Default)]
pub(super) struct ShortcutSettingsState {
    pub search: String,
    pub capturing: Option<ShortcutAction>,
}

const ALL_KEYS: &[(egui::Key, &str)] = &[
    (egui::Key::ArrowDown, "ArrowDown"),
    (egui::Key::ArrowLeft, "ArrowLeft"),
    (egui::Key::ArrowRight, "ArrowRight"),
    (egui::Key::ArrowUp, "ArrowUp"),
    (egui::Key::Escape, "Escape"),
    (egui::Key::Tab, "Tab"),
    (egui::Key::Backspace, "Backspace"),
    (egui::Key::Enter, "Enter"),
    (egui::Key::Space, "Space"),
    (egui::Key::Insert, "Insert"),
    (egui::Key::Delete, "Delete"),
    (egui::Key::Home, "Home"),
    (egui::Key::End, "End"),
    (egui::Key::PageUp, "PageUp"),
    (egui::Key::PageDown, "PageDown"),
    (egui::Key::Backslash, "Backslash"),
    (egui::Key::Slash, "Slash"),
    (egui::Key::Comma, "Comma"),
    (egui::Key::Period, "Period"),
    (egui::Key::Minus, "Minus"),
    (egui::Key::Equals, "Equals"),
    (egui::Key::OpenBracket, "["),
    (egui::Key::CloseBracket, "]"),
    (egui::Key::Semicolon, ";"),
    (egui::Key::Quote, "'"),
    (egui::Key::Backtick, "`"),
    (egui::Key::Num0, "Num0"),
    (egui::Key::Num1, "Num1"),
    (egui::Key::Num2, "Num2"),
    (egui::Key::Num3, "Num3"),
    (egui::Key::Num4, "Num4"),
    (egui::Key::Num5, "Num5"),
    (egui::Key::Num6, "Num6"),
    (egui::Key::Num7, "Num7"),
    (egui::Key::Num8, "Num8"),
    (egui::Key::Num9, "Num9"),
    (egui::Key::A, "A"),
    (egui::Key::B, "B"),
    (egui::Key::C, "C"),
    (egui::Key::D, "D"),
    (egui::Key::E, "E"),
    (egui::Key::F, "F"),
    (egui::Key::G, "G"),
    (egui::Key::H, "H"),
    (egui::Key::I, "I"),
    (egui::Key::J, "J"),
    (egui::Key::K, "K"),
    (egui::Key::L, "L"),
    (egui::Key::M, "M"),
    (egui::Key::N, "N"),
    (egui::Key::O, "O"),
    (egui::Key::P, "P"),
    (egui::Key::Q, "Q"),
    (egui::Key::R, "R"),
    (egui::Key::S, "S"),
    (egui::Key::T, "T"),
    (egui::Key::U, "U"),
    (egui::Key::V, "V"),
    (egui::Key::W, "W"),
    (egui::Key::X, "X"),
    (egui::Key::Y, "Y"),
    (egui::Key::Z, "Z"),
    (egui::Key::F1, "F1"),
    (egui::Key::F2, "F2"),
    (egui::Key::F3, "F3"),
    (egui::Key::F4, "F4"),
    (egui::Key::F5, "F5"),
    (egui::Key::F6, "F6"),
    (egui::Key::F7, "F7"),
    (egui::Key::F8, "F8"),
    (egui::Key::F9, "F9"),
    (egui::Key::F10, "F10"),
    (egui::Key::F11, "F11"),
    (egui::Key::F12, "F12"),
];

pub(super) fn str_to_egui_key(name: &str) -> Option<egui::Key> {
    ALL_KEYS
        .iter()
        .find_map(|&(k, s)| s.eq_ignore_ascii_case(name).then_some(k))
}

pub(super) fn binding_matches(binding: &KeyBinding, input: &egui::InputState) -> bool {
    let Some(key) = str_to_egui_key(&binding.key) else {
        return false;
    };
    input.modifiers.command == binding.ctrl
        && input.modifiers.shift == binding.shift
        && input.modifiers.alt == binding.alt
        && input.key_pressed(key)
}

pub(super) fn action_pressed(
    map: &ShortcutMap,
    action: ShortcutAction,
    input: &egui::InputState,
) -> bool {
    map.bindings(action)
        .iter()
        .any(|b| binding_matches(b, input))
}

pub(super) fn capture_binding(input: &egui::InputState) -> Option<KeyBinding> {
    for &(key, name) in ALL_KEYS {
        if key == egui::Key::Escape {
            continue;
        }
        if input.key_pressed(key) {
            return Some(KeyBinding::new(
                name,
                input.modifiers.command,
                input.modifiers.shift,
                input.modifiers.alt,
            ));
        }
    }
    None
}

/// Renders the customizable Keyboard Shortcuts tab inside Settings.
/// Returns `true` if `map` was modified and should be persisted.
pub(super) fn render_shortcuts_tab(
    ui: &mut egui::Ui,
    map: &mut ShortcutMap,
    state: &mut ShortcutSettingsState,
) -> bool {
    let mut changed = false;

    if let Some(target_action) = state.capturing {
        let mut cancel = false;
        let mut captured = None;
        ui.ctx().input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                cancel = true;
            } else {
                captured = capture_binding(i);
            }
        });
        if cancel {
            state.capturing = None;
        } else if let Some(binding) = captured {
            if map.add_binding(target_action, binding) {
                changed = true;
            }
            state.capturing = None;
        }
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new("Keyboard Shortcuts").size(16.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Reset All to Defaults").clicked() {
                map.reset_all();
                state.capturing = None;
                changed = true;
            }
        });
    });
    ui.label(
        RichText::new(
            "Assign one or more shortcuts to any action. Tooltips, menus, and the Help modal update immediately.",
        )
        .size(11.5)
        .weak(),
    );
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.label("Search:");
        ui.add(
            egui::TextEdit::singleline(&mut state.search)
                .hint_text("Filter actions or keys…")
                .desired_width(240.0),
        );
        if !state.search.is_empty() && ui.small_button("Clear").clicked() {
            state.search.clear();
        }
    });
    ui.add_space(8.0);

    let q = state.search.trim().to_ascii_lowercase();
    let categories = [
        "Navigation",
        "Culling & Rating",
        "Trash",
        "View & Panels",
        "Files, Tabs & App",
    ];

    for cat in categories {
        let actions: Vec<ShortcutAction> = ShortcutAction::ALL
            .iter()
            .copied()
            .filter(|a| a.category() == cat)
            .filter(|a| {
                q.is_empty()
                    || a.label().to_ascii_lowercase().contains(&q)
                    || map.display_list(*a).to_ascii_lowercase().contains(&q)
            })
            .collect();
        if actions.is_empty() {
            continue;
        }

        ui.label(
            RichText::new(cat)
                .size(12.5)
                .strong()
                .color(Color32::from_rgb(148, 163, 184)),
        );
        ui.separator();

        for action in actions {
            let bindings = map.bindings(action);
            let is_capturing = state.capturing == Some(action);
            let customized = map.is_customized(action);

            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    Vec2::new(220.0, 22.0),
                    egui::Label::new(
                        RichText::new(action.label())
                            .size(12.5)
                            .color(if customized {
                                Color32::from_rgb(251, 191, 36)
                            } else {
                                Color32::from_rgb(226, 232, 240)
                            }),
                    )
                    .truncate(),
                );

                let mut remove_idx = None;
                for (idx, binding) in bindings.iter().enumerate() {
                    let conflicts = map.conflicts(action, binding);
                    let has_conflict = !conflicts.is_empty();
                    let frame_fill = if has_conflict {
                        Color32::from_rgb(127, 29, 29)
                    } else {
                        Color32::from_rgb(30, 41, 59)
                    };
                    let stroke_color = if has_conflict {
                        Color32::from_rgb(248, 113, 113)
                    } else {
                        Color32::from_rgb(71, 85, 105)
                    };
                    let chip = egui::Frame::new()
                        .fill(frame_fill)
                        .stroke(Stroke::new(1.0, stroke_color))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.label(
                                    RichText::new(binding.display())
                                        .monospace()
                                        .size(11.5)
                                        .color(Color32::WHITE),
                                );
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×")
                                                .size(11.0)
                                                .color(Color32::from_rgb(203, 213, 225)),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Remove shortcut")
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                    if has_conflict {
                        let names = conflicts
                            .iter()
                            .map(|c| c.label())
                            .collect::<Vec<_>>()
                            .join(", ");
                        chip.response
                            .on_hover_text(format!("Conflicts with: {names}"));
                    }
                }
                if let Some(idx) = remove_idx {
                    map.remove_binding(action, idx);
                    changed = true;
                }

                if is_capturing {
                    if ui
                        .button(
                            RichText::new("Press key… (Esc cancels)")
                                .color(Color32::from_rgb(56, 189, 248)),
                        )
                        .clicked()
                    {
                        state.capturing = None;
                    }
                } else if ui
                    .small_button("+ Add")
                    .on_hover_text("Add another shortcut for this action")
                    .clicked()
                {
                    state.capturing = Some(action);
                }

                if customized
                    && ui
                        .small_button("Reset")
                        .on_hover_text("Restore default shortcut(s)")
                        .clicked()
                {
                    map.reset_action(action);
                    if is_capturing {
                        state.capturing = None;
                    }
                    changed = true;
                }
            });
            ui.add_space(3.0);
        }
        ui.add_space(8.0);
    }

    changed
}
