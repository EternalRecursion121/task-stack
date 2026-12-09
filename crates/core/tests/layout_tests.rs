use proptest::prelude::*;

use task_stack_core::{
    find_monitor_for_cursor, place_in_corner, Corner, LogicalSize, MonitorLayout, Rect,
};

#[test]
fn top_corners_never_overlap_menu_bar_on_retina_or_external() {
    // Built-in Retina 2x display with 74px physical (37pt) menu bar notch.
    let retina_work = Rect {
        x: 0,
        y: 74,
        width: 3024,
        height: 1890,
    };
    let size = LogicalSize {
        width: 340.0,
        height: 200.0,
    };

    let tr = place_in_corner(retina_work, 2.0, size, Corner::TopRight);
    assert_eq!(tr.width, 680);
    assert_eq!(tr.height, 400);
    assert_eq!(tr.x, 3024 - 680);
    assert_eq!(tr.y, 74); // flush below menu bar, never < 74

    let br = place_in_corner(retina_work, 2.0, size, Corner::BottomRight);
    assert_eq!(br.x, 3024 - 680);
    assert_eq!(br.y, 74 + 1890 - 400);

    // Same logical size moved to 1x external monitor: physical size adjusts to 340x200!
    let ext_work = Rect {
        x: 3024,
        y: 25,
        width: 1920,
        height: 1055,
    };
    let ext_tr = place_in_corner(ext_work, 1.0, size, Corner::TopRight);
    assert_eq!(ext_tr.width, 340);
    assert_eq!(ext_tr.height, 200);
    assert_eq!(ext_tr.x, 3024 + 1920 - 340);
    assert_eq!(ext_tr.y, 25);
}

#[test]
fn negative_offset_external_mounted_above_builtin_picks_and_clamps_correctly() {
    let builtin = MonitorLayout {
        bounds: Rect {
            x: 0,
            y: 0,
            width: 3024,
            height: 1964,
        },
        work_area: Rect {
            x: 0,
            y: 74,
            width: 3024,
            height: 1890,
        },
        scale_factor: 2.0,
    };
    let external_above = MonitorLayout {
        bounds: Rect {
            x: -200,
            y: -1080,
            width: 1920,
            height: 1080,
        },
        work_area: Rect {
            x: -200,
            y: -1055, // 25px menu bar at top of upper monitor
            width: 1920,
            height: 1055,
        },
        scale_factor: 1.0,
    };

    let monitors = [builtin, external_above];
    assert_eq!(find_monitor_for_cursor(&monitors, 500.0, -500.0), Some(1));
    assert_eq!(find_monitor_for_cursor(&monitors, 500.0, 500.0), Some(0));
    assert_eq!(find_monitor_for_cursor(&monitors, -500.0, -500.0), None);

    let placed = place_in_corner(
        external_above.work_area,
        external_above.scale_factor,
        LogicalSize {
            width: 340.0,
            height: 220.0,
        },
        Corner::TopRight,
    );
    assert_eq!(placed.x, -200 + 1920 - 340);
    assert_eq!(placed.y, -1055);
}

#[test]
fn oversized_panel_clamps_inside_work_area_and_never_bleeds_into_menu_bar() {
    let small_work = Rect {
        x: 0,
        y: 50,
        width: 500,
        height: 400,
    };
    let huge = LogicalSize {
        width: 800.0,
        height: 900.0,
    };

    for corner in [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ] {
        let p = place_in_corner(small_work, 2.0, huge, corner);
        assert_eq!(p.x, 0);
        assert_eq!(p.y, 50);
        assert_eq!(p.width, 500);
        assert_eq!(p.height, 400);
    }
}

proptest! {
    #[test]
    fn prop_placement_always_stays_strictly_within_work_area(
        ax in -4000i32..4000,
        ay in -4000i32..4000,
        aw in 60u32..6000,
        ah in 60u32..4000,
        scale in 0.5f64..4.0,
        lw in 1.0f64..2000.0,
        lh in 1.0f64..2000.0,
        c_idx in 0usize..4,
    ) {
        let corners = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];
        let work = Rect { x: ax, y: ay, width: aw, height: ah };
        let p = place_in_corner(work, scale, LogicalSize { width: lw, height: lh }, corners[c_idx]);

        prop_assert!(p.width >= 1 && p.width <= aw);
        prop_assert!(p.height >= 1 && p.height <= ah);
        prop_assert!(p.x >= ax);
        prop_assert!(p.y >= ay);
        prop_assert!(i64::from(p.x) + i64::from(p.width) <= i64::from(ax) + i64::from(aw));
        prop_assert!(i64::from(p.y) + i64::from(p.height) <= i64::from(ay) + i64::from(ah));
    }
}
