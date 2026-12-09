use tauri::{App, AppHandle, Manager};
use tauri_nspanel::{ManagerExt, WebviewWindowExt};

use task_stack_core::Direction;

/// Configure the app as a tray-only accessory and convert the main window into
/// a non-activating NSPanel so tiling WMs ignore it and summoning never steals
/// focus from the app underneath.
pub fn setup_panel(app: &mut App) {
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    // NSWindowStyleMaskNonactivatingPanel — clicking the panel makes it key
    // (so you can type) without activating the app.
    const NONACTIVATING_PANEL: i32 = 1 << 7;
    // NSMainMenuWindowLevel (== 24); float one level above it.
    const MAIN_MENU_WINDOW_LEVEL: i32 = 24;

    if let Some(win) = app.get_webview_window("main") {
        if let Ok(panel) = win.to_panel() {
            panel.set_style_mask(NONACTIVATING_PANEL);
            panel.set_level(MAIN_MENU_WINDOW_LEVEL + 1);
            // Float above everything, follow across spaces, and stay put when
            // another app goes fullscreen.
            //
            // tauri-nspanel's set_collection_behaviour takes cocoa's deprecated
            // NSWindowCollectionBehavior type; scope the allow to this call.
            #[allow(deprecated)]
            {
                use cocoa::appkit::NSWindowCollectionBehavior;
                panel.set_collection_behaviour(
                    NSWindowCollectionBehavior::NSWindowCollectionBehaviorCanJoinAllSpaces
                        | NSWindowCollectionBehavior::NSWindowCollectionBehaviorStationary
                        | NSWindowCollectionBehavior::NSWindowCollectionBehaviorFullScreenAuxiliary,
                );
            }
        }
    }
}

pub fn os_version() -> String {
    std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|v| !v.is_empty())
        .map(|v| format!("macOS {v}"))
        .unwrap_or_else(|| "macOS".to_string())
}

pub fn is_visible(app: &AppHandle) -> bool {
    if let Ok(panel) = app.get_webview_panel("main") {
        return panel.is_visible();
    }
    app.get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn show(app: &AppHandle) {
    if let Ok(panel) = app.get_webview_panel("main") {
        panel.show();
        // Make it key (without activating the app) so typing and the ⌘-arrow
        // corner shortcuts work immediately on summon.
        panel.make_key_window();
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn hide(app: &AppHandle) {
    if let Ok(panel) = app.get_webview_panel("main") {
        panel.order_out(None);
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

/// Install a native key-down monitor for ⌘↑ / ⌘↓ corner snapping.
///
/// WKWebView swallows ⌘↑/⌘↓ (its scroll-to-top/bottom commands) before they
/// reach the web page, so the JS handler only ever sees ⌘←/⌘→. A local NSEvent
/// monitor catches the event first and consumes it. It fires only while our app
/// is key (i.e. the panel is summoned), so it never steals ⌘-arrows globally.
#[allow(deprecated)]
pub fn install_corner_key_monitor(app: &AppHandle) {
    use block::ConcreteBlock;
    use cocoa::base::{id, nil};
    use objc::{class, msg_send, sel, sel_impl};

    const NS_EVENT_MASK_KEY_DOWN: u64 = 1 << 10;
    const NS_CMD: u64 = 1 << 20; // NSEventModifierFlagCommand
    const NS_SHIFT: u64 = 1 << 17;
    const NS_CTRL: u64 = 1 << 18;
    const NS_OPT: u64 = 1 << 19;
    const FLAGS_MASK: u64 = 0xffff_0000; // device-independent modifier flags
    const KEY_DOWN: u16 = 125;
    const KEY_UP: u16 = 126;

    let handle = app.clone();
    let block = ConcreteBlock::new(move |event: id| -> id {
        unsafe {
            let flags: u64 = msg_send![event, modifierFlags];
            let cmd_only = {
                let f = flags & FLAGS_MASK;
                (f & NS_CMD) != 0 && (f & (NS_SHIFT | NS_CTRL | NS_OPT)) == 0
            };
            if !cmd_only {
                return event;
            }
            let key_code: u16 = msg_send![event, keyCode];
            let dir = match key_code {
                KEY_UP => Direction::Up,
                KEY_DOWN => Direction::Down,
                _ => return event, // ⌘←/⌘→ flow through to the web page's handler
            };
            crate::window::cycle_corner(&handle, dir);
            nil // consume — the webview never scrolls
        }
    });
    let block = block.copy();
    unsafe {
        let _: id = msg_send![class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: NS_EVENT_MASK_KEY_DOWN
            handler: &*block];
    }
    std::mem::forget(block); // AppKit retains it; keep ours alive for the app's life
}
