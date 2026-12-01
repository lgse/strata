// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Display, WindowPlacement};

use super::{
    logical_size_from_physical, placement_monitor_dimensions, resolve_floating_monitor,
    resolve_portal_monitor, select_display_dimensions,
};
use crate::chooser::geometry::chooser_initial_dimensions;

fn display(size: (u32, u32), scale: f64, primary: bool) -> Display {
    Display {
        id: None,
        name: None,
        position: (0, 0),
        size,
        scale,
        primary,
    }
}

fn placement(
    work_area: Option<(u32, u32)>,
    display_size: Option<(u32, u32)>,
    scale: f64,
) -> WindowPlacement {
    WindowPlacement {
        scale,
        work_area: work_area.map(|size| ((0, 0), size)),
        display: display_size.map(|size| ((0, 0), size)),
        ..WindowPlacement::default()
    }
}

#[test]
fn select_display_prefers_primary_or_sole_and_falls_back_on_ambiguous_multi_monitor() {
    let secondary_small = display((800, 600), 1.0, false);
    let primary_wide = display((2560, 1440), 1.0, true);
    let wayland_second = display((1920, 1080), 1.0, false);

    assert_eq!(select_display_dimensions(&[]), None);
    assert_eq!(
        select_display_dimensions(&[secondary_small.clone(), primary_wide]),
        Some((2560, 1440)),
        "primary display wins regardless of list order"
    );
    assert_eq!(
        select_display_dimensions(std::slice::from_ref(&secondary_small)),
        Some((800, 600)),
        "sole non-primary display (single-monitor Wayland) is selected unambiguously"
    );
    assert_eq!(
        select_display_dimensions(&[secondary_small, wayland_second]),
        None,
        "multi-monitor without a primary output falls back safely to None"
    );
}

#[test]
fn logical_scaling_handles_integer_fractional_and_invalid_inputs() {
    for (physical, scale, expected, why) in [
        ((3840, 2160), 2.0, Some((1920, 1080)), "2x HiDPI 4K"),
        (
            (3840, 2160),
            1.5,
            Some((2560, 1440)),
            "1.5x fractional HiDPI 4K",
        ),
        (
            (2560, 1440),
            1.5,
            Some((1707, 960)),
            "1.5x fractional scale rounds to nearest logical pixel",
        ),
        ((0, 1080), 1.0, None, "zero width"),
        ((1920, 0), 1.0, None, "zero height"),
        ((1920, 1080), 0.0, None, "zero scale"),
        ((1920, 1080), -2.0, None, "negative scale"),
        ((1920, 1080), f64::NAN, None, "NaN scale"),
        ((1920, 1080), f64::INFINITY, None, "infinite scale"),
        (
            (10, 10),
            100.0,
            None,
            "scale too large collapses logical size below 1px",
        ),
        (
            (u32::MAX, u32::MAX),
            1e-9,
            None,
            "tiny scale overflows i32 logical dimensions",
        ),
    ] {
        assert_eq!(
            logical_size_from_physical(physical, scale),
            expected,
            "{why}"
        );
    }
}

#[test]
fn placement_monitor_dimensions_uses_logical_work_area_and_rejects_invalid_scale() {
    assert_eq!(
        placement_monitor_dimensions(&placement(Some((3840, 2080)), Some((3840, 2160)), 2.0)),
        Some((1920, 1040)),
        "uses work_area scaled to logical pixels"
    );
    assert_eq!(
        placement_monitor_dimensions(&placement(Some((3840, 2100)), Some((3840, 2160)), 1.5)),
        Some((2560, 1400)),
        "applies fractional scale to work_area"
    );
    assert_eq!(
        placement_monitor_dimensions(&placement(None, Some((1920, 1080)), 1.0)),
        Some((1920, 1080)),
        "falls back to display bounds when work_area is absent"
    );
    for (bad, why) in [
        (placement(Some((1920, 1080)), None, 0.0), "zero scale"),
        (placement(Some((1920, 1080)), None, -1.0), "negative scale"),
        (placement(Some((1920, 1080)), None, f64::NAN), "NaN scale"),
        (
            placement(Some((0, 1080)), None, 1.0),
            "zero work_area width",
        ),
        (placement(None, None, 1.0), "missing work_area and display"),
    ] {
        assert_eq!(placement_monitor_dimensions(&bad), None, "{why}");
    }
}

#[test]
fn floating_monitor_prefers_parent_placement_and_display_lazily_and_falls_back_to_displays() {
    let secondary_small_placement = placement(Some((800, 600)), Some((800, 600)), 1.0);
    let queried_displays = Cell::new(false);

    // Valid placement resolves the parent window's exact monitor without re-querying displays.
    let monitor = resolve_floating_monitor(Some(&secondary_small_placement), None, || {
        queried_displays.set(true);
        vec![display((3840, 2160), 1.5, true)]
    });
    assert_eq!(monitor, Some((800, 600)));
    assert!(!queried_displays.get());
    assert_eq!(
        chooser_initial_dimensions(monitor, Some((2000, 1400))),
        (640, 468)
    );

    // Multi-monitor Wayland: placement is None, so WindowHandle::display() resolves the parent's
    // exact output without falling back to ambiguous displays().
    let parent_display = display((3840, 2160), 1.5, false);
    let queried_displays = Cell::new(false);
    let monitor = resolve_floating_monitor(None, Some(&parent_display), || {
        queried_displays.set(true);
        vec![
            display((800, 600), 1.0, false),
            display((3840, 2160), 1.5, false),
        ]
    });
    assert_eq!(monitor, Some((2560, 1440)));
    assert!(!queried_displays.get());
    assert_eq!(chooser_initial_dimensions(monitor, None), (1000, 680));

    // Wayland single monitor (no placement, no handle display) expands up to 1000x680 on 1440p.
    let monitor = resolve_floating_monitor(None, None, || vec![display((2560, 1440), 1.0, false)]);
    assert_eq!(monitor, Some((2560, 1440)));
    assert_eq!(chooser_initial_dimensions(monitor, None), (1000, 680));

    // Degenerate placement and degenerate handle display fall back cleanly to displays().
    let broken_placement = placement(Some((1920, 1080)), None, f64::NAN);
    let broken_display = display((1920, 1080), 0.0, false);
    assert_eq!(
        resolve_floating_monitor(Some(&broken_placement), Some(&broken_display), || {
            vec![display((800, 600), 1.0, false)]
        }),
        Some((800, 600))
    );
}

#[test]
fn portal_monitor_prefers_compositor_hint_lazily_and_falls_back_to_displays() {
    let queried_displays = Cell::new(false);

    // Multi-monitor Wayland with Hyprland focused-monitor hint avoids re-querying displays.
    let monitor = resolve_portal_monitor(Some((800, 600)), || {
        queried_displays.set(true);
        vec![
            display((1920, 1080), 1.0, false),
            display((3840, 2160), 1.5, false),
        ]
    });
    assert_eq!(monitor, Some((800, 600)));
    assert!(!queried_displays.get());
    assert_eq!(
        chooser_initial_dimensions(monitor, Some((1800, 1200))),
        (640, 468)
    );

    // Multi-monitor Wayland without a compositor hint falls back to None (safe default 920x580).
    let monitor = resolve_portal_monitor(None, || {
        vec![
            display((1920, 1080), 1.0, false),
            display((3840, 2160), 1.5, false),
        ]
    });
    assert_eq!(monitor, None);
    assert_eq!(chooser_initial_dimensions(monitor, None), (920, 580));

    // Invalid compositor hint falls back to primary/sole display.
    let monitor =
        resolve_portal_monitor(Some((0, 1080)), || vec![display((2560, 1440), 1.0, true)]);
    assert_eq!(monitor, Some((2560, 1440)));
    assert_eq!(chooser_initial_dimensions(monitor, None), (1000, 680));
}
