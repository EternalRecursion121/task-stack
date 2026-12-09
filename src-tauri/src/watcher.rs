use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

const POLL_INTERVAL: Duration = Duration::from_millis(750);

/// Check `PRAGMA data_version` once and emit `tasks-changed` if another process
/// (e.g. the CLI or future hooks) has committed changes to `state.db`.
pub fn check_and_emit(app: &AppHandle) {
    let state = app.state::<AppState>();
    let current = {
        let Ok(store) = state.store.lock() else {
            return;
        };
        match store.data_version() {
            Ok(v) => v,
            Err(_) => return,
        }
    };

    let prev = state.last_data_version.swap(current, Ordering::AcqRel);
    if current != prev {
        let _ = app.emit("tasks-changed", ());
    }
}

/// Start a lightweight background thread polling `PRAGMA data_version` so
/// external CLI/hook writes show up live in the HUD.
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(POLL_INTERVAL);
        check_and_emit(&app);
    });
}
