use tauri::{App, AppHandle, Manager};

pub fn setup_panel(_app: &mut App) {}

pub fn os_version() -> String {
    std::env::consts::OS.to_string()
}

pub fn is_visible(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn show(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

pub fn invalidate_shadow(_app: &AppHandle) {}

pub fn install_corner_key_monitor(_app: &AppHandle) {}
