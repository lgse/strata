// SPDX-License-Identifier: MIT

use rune::{Display, WindowPlacement};

use super::resolved_chooser_size;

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

#[test]
fn floating_host_sizes_chooser_from_parent_placement_and_display_fallback() {
    let small_placement = WindowPlacement {
        scale: 1.0,
        work_area: Some(((0, 0), (800, 600))),
        display: Some(((0, 0), (800, 600))),
        ..WindowPlacement::default()
    };
    assert_eq!(
        resolved_chooser_size(
            Some(&small_placement),
            || vec![display((2560, 1440), 1.0, true)],
            Some((1600, 1000)),
        ),
        (640.0, 468.0),
        "floating chooser caps oversized parent against the parent window's X11 monitor work area"
    );

    assert_eq!(
        resolved_chooser_size(None, || vec![display((3840, 2160), 1.5, false)], None),
        (1000.0, 680.0),
        "single-monitor Wayland floating chooser expands on 2560x1440 logical display"
    );

    assert_eq!(
        resolved_chooser_size(
            None,
            || vec![
                display((1920, 1080), 1.0, false),
                display((2560, 1440), 1.0, false),
            ],
            None,
        ),
        (920.0, 580.0),
        "multi-monitor Wayland without placement or parent hint falls back cleanly to 920x580"
    );
}
