// SPDX-License-Identifier: MIT

use super::{
    FALLBACK_CHOOSER_HEIGHT, FALLBACK_CHOOSER_WIDTH, chooser_default_dimensions_for_monitor,
    chooser_initial_dimensions,
};

#[test]
fn chooser_initial_dimensions_scales_to_monitor_and_clamps_parent_hint() {
    for (monitor, parent, expected, why) in [
        (
            Some((800, 600)),
            None,
            (640, 468),
            "800x600 display shrinks below 920x580 so the chooser never overflows",
        ),
        (
            Some((720, 560)),
            None,
            (640, 460),
            "small display clamps to minimum chooser floor 640x460",
        ),
        (
            Some((500, 400)),
            None,
            (500, 400),
            "sub-minimum display caps to monitor bounds instead of overflowing",
        ),
        (
            Some((2560, 1440)),
            None,
            (1000, 680),
            "1440p display expands up to maximum chooser ceiling 1000x680",
        ),
        (
            Some((800, 600)),
            Some((2000, 1400)),
            (640, 468),
            "oversized parent hint is capped against a smaller monitor",
        ),
        (
            Some((720, 560)),
            Some((2000, 1400)),
            (640, 460),
            "oversized parent hint on 720x560 clamps to 640x460",
        ),
        (
            Some((2560, 1440)),
            Some((900, 620)),
            (720, 483),
            "smaller parent hint bounds the chooser on a larger monitor",
        ),
        (
            None,
            None,
            (FALLBACK_CHOOSER_WIDTH, FALLBACK_CHOOSER_HEIGHT),
            "absent monitor and parent fall back to 920x580",
        ),
        (
            Some((0, 600)),
            Some((2560, 1440)),
            (1000, 680),
            "zero monitor dimension is ignored in favor of valid parent hint",
        ),
        (
            Some((800, 600)),
            Some((-100, 400)),
            (640, 468),
            "non-positive parent hint is ignored in favor of valid monitor",
        ),
        (
            Some((0, 0)),
            Some((-1, 0)),
            (FALLBACK_CHOOSER_WIDTH, FALLBACK_CHOOSER_HEIGHT),
            "both invalid fall back to 920x580",
        ),
    ] {
        assert_eq!(
            chooser_initial_dimensions(monitor, parent),
            expected,
            "{why}"
        );
    }
}

#[test]
fn chooser_default_dimensions_rejects_non_positive_monitor_extents() {
    for (width, height) in [(0, 600), (800, 0), (-800, 600), (800, -600)] {
        assert_eq!(
            chooser_default_dimensions_for_monitor(width, height),
            (FALLBACK_CHOOSER_WIDTH, FALLBACK_CHOOSER_HEIGHT),
            "{width}x{height}"
        );
    }
}
