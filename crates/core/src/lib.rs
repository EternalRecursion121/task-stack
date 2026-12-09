pub mod error;
pub mod layout;
pub mod migrations;
pub mod model;
pub mod provider;
pub mod settings;
pub mod store;

pub use error::{ProviderError, StoreError};
pub use layout::{
    find_monitor_for_cursor, place_in_corner, LogicalSize, MonitorLayout, Placement, Rect,
};
pub use model::{parse_quick_add, Target, TargetBadge, Task, TaskState, TaskView};
pub use provider::{
    fallback_badge, CaptureResult, CaptureScope, CaptureScopeInfo, JumpOptions, Provider,
    ProviderHealth, ProviderInfo, ProviderRegistry, ProviderStatus,
};
pub use settings::{
    Corner, Direction, HotkeyAction, JumpMode, Settings, SettingsPatch,
    DEFAULT_CAPTURE_SCENE_HOTKEY, DEFAULT_CAPTURE_WS_HOTKEY, DEFAULT_SUMMON_HOTKEY,
    LEGACY_CAPTURE_SCENE_HOTKEY, LEGACY_CAPTURE_WS_HOTKEY, LEGACY_SUMMON_HOTKEY,
};
pub use store::{default_db_path, now_millis, Store};
