use std::collections::BTreeMap;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, Mutex};

use task_stack_core::{HotkeyAction, ProviderRegistry, Store};

/// Shared application state managed by Tauri.
pub struct AppState {
    pub store: Mutex<Store>,
    pub providers: Arc<ProviderRegistry>,
    pub last_data_version: AtomicI64,
    pub hotkey_errors: Mutex<BTreeMap<HotkeyAction, String>>,
}

impl AppState {
    pub fn new(store: Store, providers: ProviderRegistry) -> Self {
        let initial_version = store.data_version().unwrap_or(0);
        Self {
            store: Mutex::new(store),
            providers: Arc::new(providers),
            last_data_version: AtomicI64::new(initial_version),
            hotkey_errors: Mutex::new(BTreeMap::new()),
        }
    }
}
