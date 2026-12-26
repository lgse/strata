// SPDX-License-Identifier: MIT

use super::{
    FALLBACK_CHOOSER_HEIGHT, FALLBACK_CHOOSER_WIDTH, SizeHints,
    chooser_default_dimensions_for_monitor, chooser_initial_dimensions,
};

#[test]
fn chooser_dimensions_scale_clamp_and_reject_non_positive_extents() {
    let fallback = (FALLBACK_CHOOSER_WIDTH, FALLBACK_CHOOSER_HEIGHT);
    for (monitor, parent, expected) in [
        (Some((800, 600)), None, (640, 468)),
        (Some((720, 560)), None, (640, 460)),
        (Some((500, 400)), None, (500, 400)),
        (Some((2560, 1440)), None, (1000, 680)),
        (Some((800, 600)), Some((2000, 1400)), (640, 468)),
        (Some((720, 560)), Some((2000, 1400)), (640, 460)),
        (Some((2560, 1440)), Some((900, 620)), (720, 483)),
        (None, None, fallback),
        (Some((0, 600)), Some((2560, 1440)), (1000, 680)),
        (Some((800, 600)), Some((-100, 400)), (640, 468)),
        (Some((0, 0)), Some((-1, 0)), fallback),
    ] {
        assert_eq!(
            chooser_initial_dimensions(
                monitor,
                SizeHints {
                    saved: None,
                    parent
                }
            ),
            expected,
            "monitor={monitor:?} parent={parent:?}"
        );
    }
    let saved = Some((1600, 900));
    for (saved, monitor, parent, expected) in [
        (saved, None, None, (1600, 900)),
        (saved, Some((1920, 1080)), Some((800, 600)), (1600, 900)),
        (saved, Some((1366, 768)), None, (1366, 768)),
        (saved, Some((500, 400)), None, (500, 400)),
        (saved, Some((0, 600)), None, (1600, 900)),
        (Some((200, 100)), None, None, (640, 460)),
        (Some((200, 100)), Some((500, 400)), None, (500, 400)),
    ] {
        assert_eq!(
            chooser_initial_dimensions(monitor, SizeHints { saved, parent }),
            expected,
            "saved={saved:?} monitor={monitor:?} parent={parent:?}"
        );
    }
    for (w, h) in [(0, 600), (800, 0), (-800, 600), (800, -600)] {
        assert_eq!(
            chooser_default_dimensions_for_monitor(w, h),
            fallback,
            "{w}x{h}"
        );
    }
}
