use crate::settings::Corner;

/// Physical pixel rectangle in desktop screen coordinates (origin may be negative
/// when a secondary monitor sits above or to the left of the primary display).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Physical bounds, usable work area (excluding menu bar / Dock), and DPI scale
/// factor of a single monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorLayout {
    pub bounds: Rect,
    pub work_area: Rect,
    pub scale_factor: f64,
}

/// Requested panel dimensions in logical (CSS / points) coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogicalSize {
    pub width: f64,
    pub height: f64,
}

/// Final clamped physical placement guaranteed to sit inside `work_area`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Find the monitor whose physical `bounds` contain the cursor position.
/// Handles monitors arranged vertically or at negative offsets where OS APIs
/// like `monitor_from_point` can miss.
pub fn find_monitor_for_cursor(
    monitors: &[MonitorLayout],
    cursor_x: f64,
    cursor_y: f64,
) -> Option<usize> {
    monitors.iter().position(|m| {
        let x0 = f64::from(m.bounds.x);
        let y0 = f64::from(m.bounds.y);
        let w = f64::from(m.bounds.width);
        let h = f64::from(m.bounds.height);
        cursor_x >= x0 && cursor_x < x0 + w && cursor_y >= y0 && cursor_y < y0 + h
    })
}

/// Compute a physical window size and corner position strictly clamped within
/// the target monitor's `work_area` (excluding the macOS menu bar and Dock).
///
/// Converting `logical_size` using the *target* monitor's `scale_factor` avoids
/// Retina (2x) <-> external (1x) size/position mismatches when summoning the
/// panel onto a different screen.
pub fn place_in_corner(
    work_area: Rect,
    scale_factor: f64,
    logical_size: LogicalSize,
    corner: Corner,
) -> Placement {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };

    let req_w = if logical_size.width.is_finite() && logical_size.width > 0.0 {
        (logical_size.width * scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        1
    };
    let req_h = if logical_size.height.is_finite() && logical_size.height > 0.0 {
        (logical_size.height * scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        1
    };

    let width = req_w.min(work_area.width.max(1));
    let height = req_h.min(work_area.height.max(1));

    let max_dx = work_area.width.saturating_sub(width);
    let max_dy = work_area.height.saturating_sub(height);

    let dx = match corner {
        Corner::TopLeft | Corner::BottomLeft => 0,
        Corner::TopRight | Corner::BottomRight => max_dx,
    };
    let dy = match corner {
        Corner::TopLeft | Corner::TopRight => 0,
        Corner::BottomLeft | Corner::BottomRight => max_dy,
    };

    Placement {
        x: work_area
            .x
            .saturating_add(i32::try_from(dx).unwrap_or(i32::MAX)),
        y: work_area
            .y
            .saturating_add(i32::try_from(dy).unwrap_or(i32::MAX)),
        width,
        height,
    }
}
