use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;

// Legacy v0 defaults, preserved explicitly for existing databases during the
// v0 -> v1 migration so upgrades never silently change live hotkeys.
pub const LEGACY_SUMMON_HOTKEY: &str = "CmdOrCtrl+Space";
pub const LEGACY_CAPTURE_SCENE_HOTKEY: &str = "CmdOrCtrl+Shift+Space";
pub const LEGACY_CAPTURE_WS_HOTKEY: &str = "CmdOrCtrl+Alt+Space";

// Fresh-install defaults chosen to avoid colliding with macOS Spotlight
// (Cmd+Space), Finder search (Cmd+Opt+Space), Input Sources (Ctrl+Space),
// Emoji picker (Cmd+Ctrl+Space), and default AeroSpace Option-only chords.
pub const DEFAULT_SUMMON_HOTKEY: &str = "CmdOrCtrl+Shift+Space";
pub const DEFAULT_CAPTURE_SCENE_HOTKEY: &str = "CmdOrCtrl+Alt+Shift+Space";
pub const DEFAULT_CAPTURE_WS_HOTKEY: &str = "Alt+Shift+Space";

/// Screen corner where the panel pins itself.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Cardinal direction for keyboard corner-snapping.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Corner {
    pub fn as_str(self) -> &'static str {
        match self {
            Corner::TopLeft => "top-left",
            Corner::TopRight => "top-right",
            Corner::BottomLeft => "bottom-left",
            Corner::BottomRight => "bottom-right",
        }
    }

    /// Move one step toward a cardinal edge without changing the orthogonal axis.
    pub fn step(self, dir: Direction) -> Corner {
        match (self, dir) {
            (Corner::TopLeft | Corner::TopRight, Direction::Left) => Corner::TopLeft,
            (Corner::TopLeft | Corner::TopRight, Direction::Right) => Corner::TopRight,
            (Corner::BottomLeft | Corner::BottomRight, Direction::Left) => Corner::BottomLeft,
            (Corner::BottomLeft | Corner::BottomRight, Direction::Right) => Corner::BottomRight,
            (Corner::TopLeft | Corner::BottomLeft, Direction::Up) => Corner::TopLeft,
            (Corner::TopLeft | Corner::BottomLeft, Direction::Down) => Corner::BottomLeft,
            (Corner::TopRight | Corner::BottomRight, Direction::Up) => Corner::TopRight,
            (Corner::TopRight | Corner::BottomRight, Direction::Down) => Corner::BottomRight,
        }
    }
}

impl FromStr for Corner {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "top-left" => Ok(Corner::TopLeft),
            "top-right" => Ok(Corner::TopRight),
            "bottom-left" => Ok(Corner::BottomLeft),
            "bottom-right" => Ok(Corner::BottomRight),
            other => Err(format!("invalid corner: {other}")),
        }
    }
}

/// How single-workspace jumps behave.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JumpMode {
    /// Switch to the workspace in place on its monitor.
    #[default]
    Workspace,
    /// Pull the workspace's windows onto the currently focused monitor.
    Summon,
}

impl JumpMode {
    pub fn as_str(self) -> &'static str {
        match self {
            JumpMode::Workspace => "workspace",
            JumpMode::Summon => "summon",
        }
    }
}

impl FromStr for JumpMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "workspace" => Ok(JumpMode::Workspace),
            "summon" => Ok(JumpMode::Summon),
            other => Err(format!("invalid jump mode: {other}")),
        }
    }
}

/// Global shortcut actions configurable by the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    Summon,
    CaptureScene,
    CaptureWorkspace,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 3] = [
        HotkeyAction::Summon,
        HotkeyAction::CaptureScene,
        HotkeyAction::CaptureWorkspace,
    ];

    /// Setting key in SQLite `settings` table (kept compatible with v0 keys).
    pub fn db_key(self) -> &'static str {
        match self {
            HotkeyAction::Summon => "hotkey",
            HotkeyAction::CaptureScene => "capture_hotkey",
            HotkeyAction::CaptureWorkspace => "capture_ws_hotkey",
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            HotkeyAction::Summon => DEFAULT_SUMMON_HOTKEY,
            HotkeyAction::CaptureScene => DEFAULT_CAPTURE_SCENE_HOTKEY,
            HotkeyAction::CaptureWorkspace => DEFAULT_CAPTURE_WS_HOTKEY,
        }
    }

    pub fn legacy_default_binding(self) -> &'static str {
        match self {
            HotkeyAction::Summon => LEGACY_SUMMON_HOTKEY,
            HotkeyAction::CaptureScene => LEGACY_CAPTURE_SCENE_HOTKEY,
            HotkeyAction::CaptureWorkspace => LEGACY_CAPTURE_WS_HOTKEY,
        }
    }

    pub fn is_required(self) -> bool {
        matches!(self, HotkeyAction::Summon)
    }
}

/// Typed application settings stored in SQLite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub corner: Corner,
    pub hotkeys: BTreeMap<HotkeyAction, String>,
    pub jump_mode: JumpMode,
    pub auto_collapse: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let mut hotkeys = BTreeMap::new();
        for action in HotkeyAction::ALL {
            hotkeys.insert(action, action.default_binding().to_string());
        }
        Self {
            corner: Corner::default(),
            hotkeys,
            jump_mode: JumpMode::default(),
            auto_collapse: false,
        }
    }
}

impl Settings {
    pub fn hotkey(&self, action: HotkeyAction) -> &str {
        self.hotkeys
            .get(&action)
            .map(String::as_str)
            .unwrap_or_else(|| action.default_binding())
    }

    pub fn apply_patch(&mut self, patch: SettingsPatch) {
        if let Some(corner) = patch.corner {
            self.corner = corner;
        }
        if let Some(hotkeys) = patch.hotkeys {
            for (action, binding) in hotkeys {
                self.hotkeys.insert(action, binding.trim().to_string());
            }
        }
        if let Some(jump_mode) = patch.jump_mode {
            self.jump_mode = jump_mode;
        }
        if let Some(auto_collapse) = patch.auto_collapse {
            self.auto_collapse = auto_collapse;
        }
    }
}

/// Partial update to `Settings`. Only present fields are updated; hotkey maps
/// merge per-action rather than wiping omitted actions.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsPatch {
    #[serde(default)]
    pub corner: Option<Corner>,
    #[serde(default)]
    pub hotkeys: Option<BTreeMap<HotkeyAction, String>>,
    #[serde(default)]
    pub jump_mode: Option<JumpMode>,
    #[serde(default)]
    pub auto_collapse: Option<bool>,
}
