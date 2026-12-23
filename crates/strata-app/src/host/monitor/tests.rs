// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Display, WindowPlacement};

use super::{
    logical_size_from_physical, placement_monitor_dimensions, resolve_floating_monitor,
    resolve_portal_monitor, select_display_dimensions,
};
use crate::chooser::geometry::{SizeHints, chooser_initial_dimensions};

fn d(size: (u32, u32), scale: f64, primary: bool) -> Display {
    Display {
        id: None,
        name: None,
        position: (0, 0),
        size,
        scale,
        primary,
    }
}

fn p(work: Option<(u32, u32)>, disp: Option<(u32, u32)>, scale: f64) -> WindowPlacement {
    WindowPlacement {
        scale,
        work_area: work.map(|s| ((0, 0), s)),
        display: disp.map(|s| ((0, 0), s)),
        ..WindowPlacement::default()
    }
}

fn parent(size: (i32, i32)) -> SizeHints {
    SizeHints {
        saved: None,
        parent: Some(size),
    }
}

#[test]
fn display_scaling_placement_and_monitor_resolution() {
    let (small, primary, second) = (
        d((800, 600), 1.0, false),
        d((2560, 1440), 1.0, true),
        d((1920, 1080), 1.0, false),
    );
    assert_eq!(select_display_dimensions(&[]), None);
    assert_eq!(
        select_display_dimensions(&[small.clone(), primary]),
        Some((2560, 1440))
    );
    assert_eq!(
        select_display_dimensions(std::slice::from_ref(&small)),
        Some((800, 600))
    );
    assert_eq!(select_display_dimensions(&[small, second]), None);

    for (phys, scale, expected) in [
        ((3840, 2160), 1.5, Some((2560, 1440))),
        ((2560, 1440), 1.5, Some((1707, 960))),
        ((0, 1080), 1.0, None),
        ((1920, 1080), 0.0, None),
        ((1920, 1080), f64::NAN, None),
        ((10, 10), 100.0, None),
        ((u32::MAX, u32::MAX), 1e-9, None),
    ] {
        assert_eq!(logical_size_from_physical(phys, scale), expected);
    }

    for (pl, expected) in [
        (
            p(Some((3840, 2080)), Some((3840, 2160)), 2.0),
            Some((1920, 1040)),
        ),
        (p(None, Some((1920, 1080)), 1.0), Some((1920, 1080))),
        (p(Some((1920, 1080)), None, f64::NAN), None),
        (p(None, None, 1.0), None),
    ] {
        assert_eq!(placement_monitor_dimensions(&pl), expected);
    }

    let queried = Cell::new(false);
    let small_p = p(Some((800, 600)), Some((800, 600)), 1.0);
    let mon = resolve_floating_monitor(Some(&small_p), None, || {
        queried.set(true);
        vec![d((3840, 2160), 1.5, true)]
    });
    assert_eq!(
        (
            mon,
            queried.get(),
            chooser_initial_dimensions(mon, parent((2000, 1400)))
        ),
        (Some((800, 600)), false, (640, 468))
    );

    let parent_d = d((3840, 2160), 1.5, false);
    let mon = resolve_floating_monitor(None, Some(&parent_d), || {
        queried.set(true);
        vec![d((800, 600), 1.0, false), d((3840, 2160), 1.5, false)]
    });
    assert_eq!(
        (
            mon,
            queried.get(),
            chooser_initial_dimensions(mon, SizeHints::default())
        ),
        (Some((2560, 1440)), false, (1000, 680))
    );

    let (bad_p, bad_d) = (
        p(Some((1920, 1080)), None, f64::NAN),
        d((1920, 1080), 0.0, false),
    );
    assert_eq!(
        resolve_floating_monitor(Some(&bad_p), Some(&bad_d), || vec![d(
            (800, 600),
            1.0,
            false
        )]),
        Some((800, 600))
    );

    let mon = resolve_portal_monitor(Some((800, 600)), || {
        queried.set(true);
        vec![d((1920, 1080), 1.0, false)]
    });
    assert_eq!(
        (
            mon,
            queried.get(),
            chooser_initial_dimensions(mon, parent((1800, 1200)))
        ),
        (Some((800, 600)), false, (640, 468))
    );
    assert_eq!(
        resolve_portal_monitor(None, || vec![
            d((1920, 1080), 1.0, false),
            d((3840, 2160), 1.5, false)
        ]),
        None
    );
    assert_eq!(
        resolve_portal_monitor(Some((0, 1080)), || vec![d((2560, 1440), 1.0, true)]),
        Some((2560, 1440))
    );
}
