use std::collections::BTreeMap;

use task_stack_core::{CaptureScope, HotkeyAction, Settings};
use tauri::{AppHandle, Manager};

use crate::state::AppState;
use crate::window;

/// Register all global shortcuts from `settings`.
///
/// Unregisters previous shortcuts first to stay idempotent. Returns a map of
/// any actions whose shortcut failed to parse or register (e.g. OS conflicts
/// like Spotlight) and stores the snapshot in `AppState::hotkey_errors`.
pub fn register_hotkeys(app: &AppHandle, settings: &Settings) -> BTreeMap<HotkeyAction, String> {
    let mut errors = BTreeMap::new();

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

        let gs = app.global_shortcut();
        let _ = gs.unregister_all();

        for action in HotkeyAction::ALL {
            let binding = settings.hotkey(action).trim();
            if binding.is_empty() {
                if action.is_required() {
                    errors.insert(action, "Summon hotkey cannot be empty".to_string());
                }
                continue;
            }

            let res = gs.on_shortcut(binding, move |app, _shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                match action {
                    HotkeyAction::Summon => window::toggle_window(app),
                    HotkeyAction::CaptureScene => {
                        window::capture_context(app, CaptureScope::Scene);
                    }
                    HotkeyAction::CaptureWorkspace => {
                        window::capture_context(app, CaptureScope::Focused);
                    }
                }
            });

            if let Err(err) = res {
                errors.insert(action, err.to_string());
            }
        }
    }

    #[cfg(not(desktop))]
    {
        let _ = (app, settings);
    }

    let state = app.state::<AppState>();
    let locked = state.hotkey_errors.lock();
    if let Ok(mut guard) = locked {
        *guard = errors.clone();
    }

    errors
}
