use std::collections::BTreeMap;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, Mutex};

use task_stack_core::{HotkeyAction, LogicalSize, ProviderRegistry, Store};

const DEFAULT_WIDTH: f64 = 340.0;
const DEFAULT_HEIGHT: f64 = 200.0;

/// Shared application state managed by Tauri.
pub struct AppState {
    pub store: Mutex<Store>,
    pub providers: Arc<ProviderRegistry>,
    pub last_data_version: AtomicI64,
    pub hotkey_errors: Mutex<BTreeMap<HotkeyAction, String>>,
    /// Most recently requested logical (CSS) panel size, used to compute exact
    /// physical dimensions for whichever monitor the panel pins onto.
    pub logical_size: Mutex<LogicalSize>,
}

impl AppState {
    pub fn new(store: Store, providers: ProviderRegistry) -> Self {
        let initial_version = store.data_version().unwrap_or(0);
        Self {
            store: Mutex::new(store),
            providers: Arc::new(providers),
            last_data_version: AtomicI64::new(initial_version),
            hotkey_errors: Mutex::new(BTreeMap::new()),
            logical_size: Mutex::new(LogicalSize {
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
            }),
        }
    }
}
