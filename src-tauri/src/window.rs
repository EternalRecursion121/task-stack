use task_stack_core::{
    find_monitor_for_cursor, place_in_corner, CaptureScope, Corner, Direction, LogicalSize,
    MonitorLayout, Rect, SettingsPatch,
};
use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::platform;
use crate::state::AppState;
use crate::watcher;

fn to_monitor_layout(m: &Monitor) -> MonitorLayout {
    let pos = m.position();
    let size = m.size();
    let wa = m.work_area();
    MonitorLayout {
        bounds: Rect {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        },
        work_area: Rect {
            x: wa.position.x,
            y: wa.position.y,
            width: wa.size.width,
            height: wa.size.height,
        },
        scale_factor: m.scale_factor(),
    }
}

/// The monitor whose physical bounds contain the mouse cursor.
fn monitor_under_cursor(app: &AppHandle, win: &WebviewWindow) -> Option<Monitor> {
    let pos = app.cursor_position().ok()?;
    let monitors = win.available_monitors().ok()?;
    let layouts: Vec<MonitorLayout> = monitors.iter().map(to_monitor_layout).collect();
    let idx = find_monitor_for_cursor(&layouts, pos.x, pos.y)?;
    monitors.into_iter().nth(idx)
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

fn current_logical_size(app: &AppHandle, win: &WebviewWindow) -> LogicalSize {
    let state = app.state::<AppState>();
    if let Ok(sz) = state.logical_size.lock() {
        return *sz;
    }
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    win.outer_size()
        .map(|s| LogicalSize {
            width: f64::from(s.width) / scale,
            height: f64::from(s.height) / scale,
        })
        .unwrap_or(LogicalSize {
            width: 340.0,
            height: 200.0,
        })
}

/// Size and pin the panel strictly inside the target monitor's `work_area`
/// (excluding the menu bar and Dock), using the target monitor's scale factor
/// so moving between Retina (2x) and external (1x) displays never mispositions
/// or clips the panel into the menu bar.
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

    let layout = to_monitor_layout(&mon);
    let corner = current_corner(app);
    let logical = current_logical_size(app, &win);
    let placed = place_in_corner(layout.work_area, layout.scale_factor, logical, corner);

    let _ = win.set_size(PhysicalSize::new(placed.width, placed.height));
    let _ = win.set_position(PhysicalPosition::new(placed.x, placed.y));
    platform::invalidate_shadow(app);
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
    if platform::is_visible(app) {
        pin_to_corner(app, false);
    }
    let _ = app.emit("corner-changed", next);
}

/// Summon the widget and tell the UI to capture into a new, title-editing task.
pub fn capture_context(app: &AppHandle, scope: CaptureScope) {
    show_window(app);
    let _ = app.emit("capture-context", scope);
}
