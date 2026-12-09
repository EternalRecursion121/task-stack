use task_stack_core::{CaptureScope, Corner, Direction, SettingsPatch};
use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, WebviewWindow};

use crate::platform;
use crate::state::AppState;
use crate::watcher;

/// The monitor whose physical bounds contain the mouse cursor.
///
/// Found by manual containment against each monitor's rectangle in consistent
/// physical coordinates. Handles monitors stacked vertically or at negative
/// offsets where `monitor_from_point` can miss and strand the panel.
fn monitor_under_cursor(app: &AppHandle, win: &WebviewWindow) -> Option<Monitor> {
    let pos = app.cursor_position().ok()?;
    win.available_monitors().ok()?.into_iter().find(|m| {
        let (p, s) = (m.position(), m.size());
        let (x0, y0) = (p.x as f64, p.y as f64);
        pos.x >= x0 && pos.x < x0 + s.width as f64 && pos.y >= y0 && pos.y < y0 + s.height as f64
    })
}

fn current_corner(app: &AppHandle) -> Corner {
    let state = app.state::<AppState>();
    state
        .store
        .lock()
        .ok()
        .and_then(|s| s.get_settings().ok())
        .map(|s| s.corner)
        .unwrap_or_default()
}

/// Pin the panel to the configured corner.
///
/// When `use_cursor` is true (summon via hotkey/tray), snaps to the monitor
/// under the cursor. When false (re-pin after content resize or corner change),
/// stays on whichever monitor the panel is already on.
pub fn pin_to_corner(app: &AppHandle, use_cursor: bool) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };

    let cursor_mon = if use_cursor {
        monitor_under_cursor(app, &win)
    } else {
        None
    };
    let Some(mon) = cursor_mon
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten())
    else {
        return;
    };

    // work_area excludes the menu bar and Dock, so corners sit flush but clear.
    let area = mon.work_area();
    let (ax, ay) = (area.position.x, area.position.y);
    let (aw, ah) = (area.size.width as i32, area.size.height as i32);

    let Ok(ws) = win.outer_size() else {
        return;
    };
    let (ww, wh) = (ws.width as i32, ws.height as i32);

    let corner = current_corner(app);
    let (x, y) = match corner {
        Corner::TopLeft => (ax, ay),
        Corner::BottomLeft => (ax, ay + ah - wh),
        Corner::BottomRight => (ax + aw - ww, ay + ah - wh),
        Corner::TopRight => (ax + aw - ww, ay),
    };
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

pub fn show_window(app: &AppHandle) {
    pin_to_corner(app, true);
    platform::show(app);
    watcher::check_and_emit(app);
}

pub fn hide_panel(app: &AppHandle) {
    platform::hide(app);
}

pub fn toggle_window(app: &AppHandle) {
    if platform::is_visible(app) {
        hide_panel(app);
    } else {
        show_window(app);
    }
}

/// Move the panel one corner in the given direction, persist it, and notify the
/// UI so the Settings view stays in sync.
pub fn cycle_corner(app: &AppHandle, dir: Direction) {
    let current = current_corner(app);
    let next = current.step(dir);
    if next == current {
        return;
    }
    {
        let state = app.state::<AppState>();
        let locked = state.store.lock();
        if let Ok(mut store) = locked {
            let _ = store.update_settings(SettingsPatch {
                corner: Some(next),
                ..Default::default()
            });
        }
    }
    pin_to_corner(app, false);
    let _ = app.emit("corner-changed", next);
}

/// Summon the widget and tell the UI to capture into a new, title-editing task.
pub fn capture_context(app: &AppHandle, scope: CaptureScope) {
    show_window(app);
    let _ = app.emit("capture-context", scope);
}
