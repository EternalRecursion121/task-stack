mod commands;
mod hotkeys;
mod platform;
mod state;
mod tray;
mod watcher;
mod window;

use task_stack_core::Store;
use task_stack_providers::default_registry;
use tauri::Manager;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let store = Store::open_default().expect("failed to open task-stack database");
    let initial_settings = store.get_settings().unwrap_or_default();
    let app_state = AppState::new(store, default_registry());

    let mut builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());

    #[cfg(target_os = "macos")]
    {
        builder = builder.plugin(tauri_nspanel::init());
    }

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_global_shortcut::Builder::new().build())
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                None,
            ));
    }

    builder
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::list_tasks,
            commands::create_task,
            commands::set_state,
            commands::update_title,
            commands::set_notes,
            commands::set_target,
            commands::delete_task,
            commands::reorder,
            commands::get_settings,
            commands::update_settings,
            commands::step_corner,
            commands::get_autostart,
            commands::set_autostart,
            commands::hide_window,
            commands::quit_app,
            commands::set_size,
            commands::list_providers,
            commands::provider_setup,
            commands::capture_target,
            commands::jump_task,
            commands::open_url,
        ])
        .setup(move |app| {
            platform::setup_panel(app);
            tray::setup_tray(app)?;

            // Window starts hidden (`visible: false`); swizzle to NSPanel and
            // pin to the saved corner BEFORE showing so WindowServer never
            // paints a stale pre-pin frame at top-right.
            let handle = app.handle().clone();
            window::show_window(&handle);
            let _ = hotkeys::register_hotkeys(&handle, &initial_settings);
            platform::install_corner_key_monitor(&handle);
            watcher::spawn(handle);

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the panel just hides it; the app keeps running in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                window::hide_panel(window.app_handle());
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
