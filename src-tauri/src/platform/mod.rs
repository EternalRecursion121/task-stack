#[cfg(not(target_os = "macos"))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(not(target_os = "macos"))]
pub use fallback::{
    hide, install_corner_key_monitor, invalidate_shadow, is_visible, os_version, setup_panel, show,
};
#[cfg(target_os = "macos")]
pub use macos::{
    hide, install_corner_key_monitor, invalidate_shadow, is_visible, os_version, setup_panel, show,
};
