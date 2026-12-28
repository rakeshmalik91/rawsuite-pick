//! Customizable multi-binding keyboard shortcuts for RawSuite: Pick.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A single key combination (key name + modifier flags).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyBinding {
    /// Canonical key identifier (e.g. `"ArrowRight"`, `"P"`, `"Slash"`, `"F11"`).
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl KeyBinding {
    pub fn new(key: impl Into<String>, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            key: key.into(),
            ctrl,
            shift,
            alt,
        }
    }

    pub fn simple(key: impl Into<String>) -> Self {
        Self::new(key, false, false, false)
    }

    pub fn ctrl(key: impl Into<String>) -> Self {
        Self::new(key, true, false, false)
    }

    pub fn ctrl_shift(key: impl Into<String>) -> Self {
        Self::new(key, true, true, false)
    }

    pub fn ctrl_alt(key: impl Into<String>) -> Self {
        Self::new(key, true, false, true)
    }

    pub fn shift(key: impl Into<String>) -> Self {
        Self::new(key, false, true, false)
    }

    /// Formats this binding for tooltips, menus, and the Help modal.
    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        let key_label = match self.key.as_str() {
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            "Backslash" => "\\",
            "Slash" => "/",
            "Escape" => "Esc",
            "Delete" => "Delete",
            "Backspace" => "Backspace",
            "Enter" => "Enter",
            "Space" => "Space",
            "Tab" => "Tab",
            "Comma" => ",",
            "Period" => ".",
            "Minus" => "-",
            "Equals" => "=",
            "Num0" => "0",
            "Num1" => "1",
            "Num2" => "2",
            "Num3" => "3",
            "Num4" => "4",
            "Num5" => "5",
            other => other,
        };
        parts.push(key_label);
        parts.join("+")
    }
}

/// Every customizable shortcut action in RawSuite: Pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    PrevImage,
    NextImage,
    PrevImageExtend,
    NextImageExtend,
    JumpBack10,
    JumpForward10,
    FirstImage,
    LastImage,
    SelectAll,
    Pick,
    Unpick,
    Reject,
    Unreject,
    Unmark,
    Rate0,
    Rate1,
    Rate2,
    Rate3,
    Rate4,
    Rate5,
    TrashCurrent,
    TrashRejected,
    TrashPicked,
    TrashUnmarked,
    ViewLoupe,
    ViewGrid,
    ViewCompare,
    PinCompare,
    ViewMultiCompare,
    PinMultiCompare,
    ToggleZoom,
    FitScreen,
    ToggleFullRaw,
    ToggleFocusPeaking,
    ToggleClipping,
    ToggleInspector,
    ToggleFilmstrip,
    ToggleAutoAdvance,
    ToggleFullscreen,
    RefreshFolder,
    OpenFolder,
    NewTab,
    CloseTab,
    CopyFile,
    PasteFile,
    Export,
    OpenInDevelop,
    OpenSettings,
    ToggleHelp,
}

impl ShortcutAction {
    pub const ALL: &'static [ShortcutAction] = &[
        Self::PrevImage,
        Self::NextImage,
        Self::PrevImageExtend,
        Self::NextImageExtend,
        Self::JumpBack10,
        Self::JumpForward10,
        Self::FirstImage,
        Self::LastImage,
        Self::SelectAll,
        Self::Pick,
        Self::Unpick,
        Self::Reject,
        Self::Unreject,
        Self::Unmark,
        Self::Rate0,
        Self::Rate1,
        Self::Rate2,
        Self::Rate3,
        Self::Rate4,
        Self::Rate5,
        Self::TrashCurrent,
        Self::TrashRejected,
        Self::TrashPicked,
        Self::TrashUnmarked,
        Self::ViewLoupe,
        Self::ViewGrid,
        Self::ViewCompare,
        Self::PinCompare,
        Self::ViewMultiCompare,
        Self::PinMultiCompare,
        Self::ToggleZoom,
        Self::FitScreen,
        Self::ToggleFullRaw,
        Self::ToggleFocusPeaking,
        Self::ToggleClipping,
        Self::ToggleInspector,
        Self::ToggleFilmstrip,
        Self::ToggleAutoAdvance,
        Self::ToggleFullscreen,
        Self::RefreshFolder,
        Self::OpenFolder,
        Self::NewTab,
        Self::CloseTab,
        Self::CopyFile,
        Self::PasteFile,
        Self::Export,
        Self::OpenInDevelop,
        Self::OpenSettings,
        Self::ToggleHelp,
    ];

    pub fn category(self) -> &'static str {
        match self {
            Self::PrevImage
            | Self::NextImage
            | Self::PrevImageExtend
            | Self::NextImageExtend
            | Self::JumpBack10
            | Self::JumpForward10
            | Self::FirstImage
            | Self::LastImage
            | Self::SelectAll
            | Self::RefreshFolder => "Navigation",
            Self::Pick
            | Self::Unpick
            | Self::Reject
            | Self::Unreject
            | Self::Unmark
            | Self::Rate0
            | Self::Rate1
            | Self::Rate2
            | Self::Rate3
            | Self::Rate4
            | Self::Rate5
            | Self::ToggleAutoAdvance => "Culling & Rating",
            Self::TrashCurrent | Self::TrashRejected | Self::TrashPicked | Self::TrashUnmarked => {
                "Trash"
            }
            Self::ViewLoupe
            | Self::ViewGrid
            | Self::ViewCompare
            | Self::PinCompare
            | Self::ViewMultiCompare
            | Self::PinMultiCompare
            | Self::ToggleZoom
            | Self::FitScreen
            | Self::ToggleFullRaw
            | Self::ToggleFocusPeaking
            | Self::ToggleClipping
            | Self::ToggleInspector
            | Self::ToggleFilmstrip
            | Self::ToggleFullscreen => "View & Panels",
            Self::OpenFolder
            | Self::NewTab
            | Self::CloseTab
            | Self::CopyFile
            | Self::PasteFile
            | Self::Export
            | Self::OpenInDevelop
            | Self::OpenSettings
            | Self::ToggleHelp => "Files, Tabs & App",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PrevImage => "Previous image",
            Self::NextImage => "Next image",
            Self::PrevImageExtend => "Previous image (extend selection)",
            Self::NextImageExtend => "Next image (extend selection)",
            Self::JumpBack10 => "Jump back 10 images",
            Self::JumpForward10 => "Jump forward 10 images",
            Self::FirstImage => "First image",
            Self::LastImage => "Last image",
            Self::SelectAll => "Select all visible images",
            Self::Pick => "Flag (Pick)",
            Self::Unpick => "Unpick",
            Self::Reject => "Reject",
            Self::Unreject => "Unreject",
            Self::Unmark => "Unmark",
            Self::Rate0 => "Clear rating (0 stars)",
            Self::Rate1 => "Rate 1 star",
            Self::Rate2 => "Rate 2 stars",
            Self::Rate3 => "Rate 3 stars",
            Self::Rate4 => "Rate 4 stars",
            Self::Rate5 => "Rate 5 stars",
            Self::TrashCurrent => "Move current image to Trash",
            Self::TrashRejected => "Move all Rejected to Trash",
            Self::TrashPicked => "Move all Flagged to Trash",
            Self::TrashUnmarked => "Move all Unmarked to Trash",
            Self::ViewLoupe => "Loupe view",
            Self::ViewGrid => "Toggle Grid view",
            Self::ViewCompare => "Toggle 2-Up Compare",
            Self::PinCompare => "Pin photo to 2-Up Compare",
            Self::ViewMultiCompare => "Toggle Multi-Compare",
            Self::PinMultiCompare => "Pin photo to Multi-Compare",
            Self::ToggleZoom => "Toggle 1:1 (100%) zoom",
            Self::FitScreen => "Fit to screen",
            Self::ToggleFullRaw => "Toggle full RAW demosaic",
            Self::ToggleFocusPeaking => "Toggle focus peaking",
            Self::ToggleClipping => "Toggle clipping warning",
            Self::ToggleInspector => "Toggle Inspector panel",
            Self::ToggleFilmstrip => "Toggle Filmstrip",
            Self::ToggleAutoAdvance => "Toggle Auto-Advance",
            Self::ToggleFullscreen => "Toggle fullscreen",
            Self::RefreshFolder => "Refresh active folder",
            Self::OpenFolder => "Open folder in tab",
            Self::NewTab => "Open folder in new tab",
            Self::CloseTab => "Close active tab",
            Self::CopyFile => "Copy active file",
            Self::PasteFile => "Paste file into folder",
            Self::Export => "Toggle Export modal",
            Self::OpenInDevelop => "Open in RawSuite: Develop",
            Self::OpenSettings => "Toggle Settings",
            Self::ToggleHelp => "Toggle Help & Shortcuts modal",
        }
    }

    pub fn default_bindings(self) -> Vec<KeyBinding> {
        match self {
            Self::PrevImage => vec![KeyBinding::simple("ArrowLeft")],
            Self::NextImage => vec![KeyBinding::simple("ArrowRight"), KeyBinding::simple("Space")],
            Self::PrevImageExtend => vec![KeyBinding::shift("ArrowLeft")],
            Self::NextImageExtend => vec![KeyBinding::shift("ArrowRight")],
            Self::JumpBack10 => vec![KeyBinding::simple("PageUp")],
            Self::JumpForward10 => vec![KeyBinding::simple("PageDown")],
            Self::FirstImage => vec![KeyBinding::simple("Home")],
            Self::LastImage => vec![KeyBinding::simple("End")],
            Self::SelectAll => vec![KeyBinding::ctrl("A")],
            Self::Pick => vec![KeyBinding::simple("P")],
            Self::Unpick => vec![KeyBinding::shift("P")],
            Self::Reject => vec![KeyBinding::simple("X")],
            Self::Unreject => vec![KeyBinding::shift("X")],
            Self::Unmark => vec![KeyBinding::simple("U")],
            Self::Rate0 => vec![KeyBinding::simple("Num0")],
            Self::Rate1 => vec![KeyBinding::simple("Num1")],
            Self::Rate2 => vec![KeyBinding::simple("Num2")],
            Self::Rate3 => vec![KeyBinding::simple("Num3")],
            Self::Rate4 => vec![KeyBinding::simple("Num4")],
            Self::Rate5 => vec![KeyBinding::simple("Num5")],
            Self::TrashCurrent => {
                vec![KeyBinding::simple("Delete"), KeyBinding::simple("Backspace")]
            }
            Self::TrashRejected => vec![KeyBinding::ctrl("Backspace")],
            Self::TrashPicked => vec![KeyBinding::ctrl_shift("Backspace")],
            Self::TrashUnmarked => vec![KeyBinding::ctrl_alt("Backspace")],
            Self::ViewLoupe => vec![KeyBinding::simple("E")],
            Self::ViewGrid => vec![KeyBinding::simple("G")],
            Self::ViewCompare => vec![KeyBinding::simple("C")],
            Self::PinCompare => vec![KeyBinding::shift("C")],
            Self::ViewMultiCompare => vec![KeyBinding::simple("S")],
            Self::PinMultiCompare => vec![KeyBinding::shift("S")],
            Self::ToggleZoom => vec![KeyBinding::simple("Z")],
            Self::FitScreen => vec![],
            Self::ToggleFullRaw => vec![KeyBinding::simple("A"), KeyBinding::simple("R")],
            Self::ToggleFocusPeaking => vec![KeyBinding::simple("K")],
            Self::ToggleClipping => vec![KeyBinding::simple("J")],
            Self::ToggleInspector => vec![KeyBinding::simple("I")],
            Self::ToggleFilmstrip => vec![KeyBinding::shift("F")],
            Self::ToggleAutoAdvance => vec![],
            Self::ToggleFullscreen => vec![KeyBinding::simple("F"), KeyBinding::simple("F11")],
            Self::RefreshFolder => vec![KeyBinding::simple("F5")],
            Self::OpenFolder => vec![KeyBinding::ctrl("O")],
            Self::NewTab => vec![KeyBinding::ctrl("T")],
            Self::CloseTab => vec![KeyBinding::ctrl("W")],
            Self::CopyFile => vec![KeyBinding::ctrl("C")],
            Self::PasteFile => vec![KeyBinding::ctrl("V")],
            Self::Export => vec![KeyBinding::ctrl_shift("E")],
            Self::OpenInDevelop => vec![KeyBinding::ctrl("E")],
            Self::OpenSettings => vec![KeyBinding::ctrl("Comma")],
            Self::ToggleHelp => vec![KeyBinding::simple("F1"), KeyBinding::shift("Slash")],
        }
    }
}

/// Persisted shortcut override map (missing entries fall back to defaults).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShortcutMap {
    overrides: BTreeMap<ShortcutAction, Vec<KeyBinding>>,
}

impl ShortcutMap {
    pub fn bindings(&self, action: ShortcutAction) -> Vec<KeyBinding> {
        self.overrides
            .get(&action)
            .cloned()
            .unwrap_or_else(|| action.default_bindings())
    }

    pub fn is_customized(&self, action: ShortcutAction) -> bool {
        self.overrides
            .get(&action)
            .is_some_and(|b| b != &action.default_bindings())
    }

    pub fn add_binding(&mut self, action: ShortcutAction, binding: KeyBinding) -> bool {
        let mut list = self.bindings(action);
        if list.contains(&binding) {
            return false;
        }
        list.push(binding);
        self.set_bindings(action, list);
        true
    }

    pub fn remove_binding(&mut self, action: ShortcutAction, index: usize) {
        let mut list = self.bindings(action);
        if index < list.len() {
            list.remove(index);
            self.set_bindings(action, list);
        }
    }

    pub fn set_bindings(&mut self, action: ShortcutAction, bindings: Vec<KeyBinding>) {
        if bindings == action.default_bindings() {
            self.overrides.remove(&action);
        } else {
            self.overrides.insert(action, bindings);
        }
    }

    pub fn reset_action(&mut self, action: ShortcutAction) {
        self.overrides.remove(&action);
    }

    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    pub fn display_list(&self, action: ShortcutAction) -> String {
        let list = self.bindings(action);
        if list.is_empty() {
            "Unbound".to_string()
        } else {
            list.iter()
                .map(KeyBinding::display)
                .collect::<Vec<_>>()
                .join(" / ")
        }
    }

    pub fn tooltip(&self, base: &str, action: ShortcutAction) -> String {
        let list = self.bindings(action);
        if list.is_empty() {
            base.to_string()
        } else {
            let keys = list
                .iter()
                .map(KeyBinding::display)
                .collect::<Vec<_>>()
                .join(" / ");
            format!("{base} [{keys}]")
        }
    }

    pub fn conflicts(&self, action: ShortcutAction, binding: &KeyBinding) -> Vec<ShortcutAction> {
        ShortcutAction::ALL
            .iter()
            .copied()
            .filter(|&other| other != action && self.bindings(other).contains(binding))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_map_supports_multiple_bindings_and_reset() {
        let mut map = ShortcutMap::default();
        assert_eq!(map.bindings(ShortcutAction::Pick).len(), 1);
        assert!(map.add_binding(ShortcutAction::Pick, KeyBinding::simple("Num9")));
        assert!(!map.add_binding(ShortcutAction::Pick, KeyBinding::simple("Num9")));
        assert_eq!(map.display_list(ShortcutAction::Pick), "P / Num9");
        map.remove_binding(ShortcutAction::Pick, 0);
        assert_eq!(map.display_list(ShortcutAction::Pick), "Num9");
        map.reset_action(ShortcutAction::Pick);
        assert_eq!(map.display_list(ShortcutAction::Pick), "P");
    }

    #[test]
    fn shortcut_map_serde_roundtrip() {
        let mut map = ShortcutMap::default();
        map.add_binding(ShortcutAction::Pick, KeyBinding::simple("W"));
        let json = serde_json::to_string(&map).unwrap();
        let back: ShortcutMap = serde_json::from_str(&json).unwrap();
        assert_eq!(back, map);
    }
}
