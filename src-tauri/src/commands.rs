use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use task_stack_core::{
    CaptureResult, CaptureScope, Direction, HotkeyAction, JumpOptions, LogicalSize, ProviderInfo,
    Settings, SettingsPatch, Target, TaskState, TaskView,
};
use tauri::{AppHandle, State};

use crate::hotkeys;
use crate::platform;
use crate::state::AppState;
use crate::window;

fn map_err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Serialize)]
pub struct AppInfo {
    pub app_version: String,
    pub os_version: String,
}

#[derive(Serialize)]
pub struct Bootstrap {
    pub tasks: Vec<TaskView>,
    pub settings: Settings,
    pub providers: Vec<ProviderInfo>,
    pub hotkey_errors: BTreeMap<HotkeyAction, String>,
    pub app_info: AppInfo,
}

#[derive(Serialize)]
pub struct UpdateSettingsResponse {
    pub settings: Settings,
    pub hotkey_errors: BTreeMap<HotkeyAction, String>,
}

// ---------- bootstrap & task commands ----------

#[tauri::command]
pub async fn bootstrap(state: State<'_, AppState>) -> Result<Bootstrap, String> {
    // Probe providers and OS version BEFORE snapshotting SQLite so tasks added
    // by the CLI during startup probes are included in the bootstrap response.
    let reg = Arc::clone(&state.providers);
    let (providers, os_version) = tauri::async_runtime::spawn_blocking(move || {
        let infos = reg.infos();
        let os_version = platform::os_version();
        (infos, os_version)
    })
    .await
    .map_err(map_err)?;

    let (tasks, settings) = {
        let store = state.store.lock().map_err(map_err)?;
        let tasks = store.list_tasks().map_err(map_err)?;
        let settings = store.get_settings().map_err(map_err)?;
        (tasks, settings)
    };
    let tasks = state.providers.resolve_tasks(tasks);

    let hotkey_errors = state.hotkey_errors.lock().map_err(map_err)?.clone();

    Ok(Bootstrap {
        tasks,
        settings,
        providers,
        hotkey_errors,
        app_info: AppInfo {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            os_version,
        },
    })
}

#[tauri::command]
pub fn list_tasks(state: State<'_, AppState>) -> Result<Vec<TaskView>, String> {
    let store = state.store.lock().map_err(map_err)?;
    let tasks = store.list_tasks().map_err(map_err)?;
    Ok(state.providers.resolve_tasks(tasks))
}

#[tauri::command]
pub fn create_task(
    state: State<'_, AppState>,
    title: String,
    project: Option<String>,
    target: Option<Target>,
) -> Result<TaskView, String> {
    let store = state.store.lock().map_err(map_err)?;
    let task = store
        .create_task(&title, project, target)
        .map_err(map_err)?;
    Ok(state.providers.resolve_task(task))
}

#[tauri::command]
pub fn set_state(
    app_state: State<'_, AppState>,
    id: String,
    state: TaskState,
) -> Result<TaskView, String> {
    let store = app_state.store.lock().map_err(map_err)?;
    let task = store.set_state(&id, state).map_err(map_err)?;
    Ok(app_state.providers.resolve_task(task))
}

#[tauri::command]
pub fn update_title(
    state: State<'_, AppState>,
    id: String,
    title: String,
    project: Option<String>,
) -> Result<TaskView, String> {
    let store = state.store.lock().map_err(map_err)?;
    let task = store.update_title(&id, &title, project).map_err(map_err)?;
    Ok(state.providers.resolve_task(task))
}

#[tauri::command]
pub fn set_notes(
    state: State<'_, AppState>,
    id: String,
    notes: Option<String>,
) -> Result<TaskView, String> {
    let store = state.store.lock().map_err(map_err)?;
    let task = store.set_notes(&id, notes).map_err(map_err)?;
    Ok(state.providers.resolve_task(task))
}

#[tauri::command]
pub fn set_target(
    state: State<'_, AppState>,
    id: String,
    target: Option<Target>,
) -> Result<TaskView, String> {
    let store = state.store.lock().map_err(map_err)?;
    let task = store.set_target(&id, target).map_err(map_err)?;
    Ok(state.providers.resolve_task(task))
}

#[tauri::command]
pub fn delete_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let store = state.store.lock().map_err(map_err)?;
    store.delete_task(&id).map_err(map_err)
}

#[tauri::command]
pub fn reorder(state: State<'_, AppState>, ids: Vec<String>) -> Result<(), String> {
    let mut store = state.store.lock().map_err(map_err)?;
    store.reorder(&ids).map_err(map_err)
}

// ---------- settings & window commands ----------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    let store = state.store.lock().map_err(map_err)?;
    store.get_settings().map_err(map_err)
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: SettingsPatch,
) -> Result<UpdateSettingsResponse, String> {
    let old_settings = {
        let store = state.store.lock().map_err(map_err)?;
        store.get_settings().map_err(map_err)?
    };

    let mut candidate = old_settings.clone();
    candidate.apply_patch(patch.clone());

    let hotkey_errors = if let Some(patched_hotkeys) = &patch.hotkeys {
        let errors = hotkeys::register_hotkeys(&app, &candidate);
        // Reject the update (and restore previous bindings) if any newly edited
        // hotkey failed to parse or register.
        let patched_failure = patched_hotkeys
            .keys()
            .find_map(|action| errors.get(action).map(|msg| (*action, msg.clone())));
        if let Some((_action, msg)) = patched_failure {
            let _ = hotkeys::register_hotkeys(&app, &old_settings);
            return Err(msg);
        }
        errors
    } else {
        state.hotkey_errors.lock().map_err(map_err)?.clone()
    };

    let saved = {
        let mut store = state.store.lock().map_err(map_err)?;
        store.update_settings(patch.clone()).map_err(map_err)?
    };

    if patch.corner.is_some() && platform::is_visible(&app) {
        window::pin_to_corner(&app, false);
    }

    Ok(UpdateSettingsResponse {
        settings: saved,
        hotkey_errors,
    })
}

#[tauri::command]
pub fn step_corner(app: AppHandle, direction: Direction) {
    window::cycle_corner(&app, direction);
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Result<bool, String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        return app.autolaunch().is_enabled().map_err(map_err);
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Ok(false)
    }
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let mgr = app.autolaunch();
        return if enabled {
            mgr.enable().map_err(map_err)
        } else {
            mgr.disable().map_err(map_err)
        };
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, enabled);
        Ok(())
    }
}

#[tauri::command]
pub fn hide_window(app: AppHandle) {
    window::hide_panel(&app);
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Record the requested logical size and, if the panel is currently visible,
/// resize and re-pin strictly within the panel's current monitor work area.
#[tauri::command]
pub fn set_size(
    app: AppHandle,
    state: State<'_, AppState>,
    width: f64,
    height: f64,
) -> Result<(), String> {
    if let Ok(mut sz) = state.logical_size.lock() {
        *sz = LogicalSize { width, height };
    }
    if platform::is_visible(&app) {
        window::pin_to_corner(&app, false);
    }
    Ok(())
}

// ---------- provider commands ----------
//
// All provider commands run off the main thread (`async` + `spawn_blocking`).
// On macOS, calling `aerospace workspace <name>` synchronously on the main
// thread deadlocks when AeroSpace calls back into our app via Accessibility.

#[tauri::command]
pub async fn list_providers(state: State<'_, AppState>) -> Result<Vec<ProviderInfo>, String> {
    let reg = Arc::clone(&state.providers);
    tauri::async_runtime::spawn_blocking(move || reg.infos())
        .await
        .map_err(map_err)
}

#[tauri::command]
pub async fn provider_setup(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<Vec<ProviderInfo>, String> {
    let reg = Arc::clone(&state.providers);
    tauri::async_runtime::spawn_blocking(move || {
        reg.setup(&provider_id)?;
        Ok::<Vec<ProviderInfo>, task_stack_core::ProviderError>(reg.infos())
    })
    .await
    .map_err(map_err)?
    .map_err(map_err)
}

#[tauri::command]
pub async fn capture_target(
    state: State<'_, AppState>,
    provider_id: Option<String>,
    scope: CaptureScope,
) -> Result<CaptureResult, String> {
    let reg = Arc::clone(&state.providers);
    tauri::async_runtime::spawn_blocking(move || reg.capture(provider_id.as_deref(), scope))
        .await
        .map_err(map_err)?
        .map_err(map_err)
}

#[tauri::command]
pub async fn jump_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let (target, mode) = {
        let store = state.store.lock().map_err(map_err)?;
        let task = store.get_task(&id).map_err(map_err)?;
        let settings = store.get_settings().map_err(map_err)?;
        (task.target, settings.jump_mode)
    };
    let Some(target) = target else {
        return Ok(());
    };
    let reg = Arc::clone(&state.providers);
    tauri::async_runtime::spawn_blocking(move || reg.jump(&target, &JumpOptions { mode }))
        .await
        .map_err(map_err)?
        .map_err(map_err)
}

/// Open an external http/https URL through the same validated `UrlProvider`
/// used by task jumps (never via a separate unvalidated opener path).
#[tauri::command]
pub async fn open_url(state: State<'_, AppState>, url: String) -> Result<(), String> {
    let reg = Arc::clone(&state.providers);
    let target = Target::Url { url };
    tauri::async_runtime::spawn_blocking(move || reg.jump(&target, &JumpOptions::default()))
        .await
        .map_err(map_err)?
        .map_err(map_err)
}
