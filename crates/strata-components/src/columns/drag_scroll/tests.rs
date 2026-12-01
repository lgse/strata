// SPDX-License-Identifier: MIT

use super::speed::{
    EDGE_MARGIN, MAX_HORIZONTAL_SPEED, MAX_VERTICAL_SPEED, RAMP, band_direction, edge_direction,
    scroll_speed,
};
use super::{ColumnGeometry, DragScroll, Scroll, StripGeometry};
use crate::contract::{Point, Rect};

fn strip(offset: f32, max: f32, listing: f32) -> StripGeometry {
    StripGeometry {
        strip: Rect::new(0.0, 40.0, 900.0, 600.0),
        offset,
        max,
        columns: (0..3)
            .map(|i| {
                let left = i as f32 * 300.0;
                ColumnGeometry {
                    left,
                    right: left + 300.0,
                    listing: Rect::new(left, 80.0, 300.0, 560.0),
                    offset: listing,
                    max: 2_000.0,
                }
            })
            .collect(),
    }
}

#[test]
fn edge_speed_curve_and_dwell_restart() {
    let full = RAMP * 2;
    for at in [0.0, 8.0, 16.0] {
        assert_eq!(edge_direction(at, 900.0), -1.0);
        assert_eq!(edge_direction(900.0 - at, 900.0), 1.0);
    }
    assert!(edge_direction(30.0, 900.0).abs() < 1.0);
    assert_eq!(edge_direction(EDGE_MARGIN, 900.0), 0.0);
    assert_eq!(edge_direction(450.0, 900.0), 0.0);
    assert_eq!(edge_direction(5.0, 80.0), 0.0);
    assert_eq!(band_direction(10.0, 100.0, 500.0), 0.0);
    assert_eq!(scroll_speed(1.0, full, MAX_HORIZONTAL_SPEED), 720.0);
    assert_eq!(scroll_speed(-1.0, full, MAX_VERTICAL_SPEED), -520.0);

    let geo = strip(300.0, 600.0, 0.0);
    let mut m = DragScroll::new();
    assert!(m.over(Some(Point::new(5.0, 300.0))));
    let step = m.step(0.0, &geo, true);
    assert!(matches!(step.strip, Some(Scroll::Glide(x)) if x < 300.0) && step.wake);

    // Animations off: instant floor step, then dwell resets on direction reversal.
    let mut m = DragScroll::new();
    m.over(Some(Point::new(5.0, 300.0)));
    assert!(
        matches!(m.step(0.0, &geo, false).strip, Some(Scroll::Instant(x)) if (300.0 - x - 720.0 * 0.35 * 0.016).abs() < 0.01)
    );
    m.over(Some(Point::new(895.0, 300.0)));
    assert!(
        matches!(m.step(1.0, &geo, false).strip, Some(Scroll::Instant(x)) if x > 300.0 && x - 300.0 < 720.0 * 0.36 * 0.05)
    );
}

#[test]
fn drag_scroll_stops_listings_and_hover_tracking() {
    let geo = strip(300.0, 600.0, 0.0);
    let started = || {
        let mut m = DragScroll::new();
        m.over(Some(Point::new(5.0, 300.0)));
        m.step(0.0, &geo, true);
        assert!(m.scrolling());
        m
    };

    // Leaving edge, leaving strip, or ending drag emits Stop; at end stays idle.
    for next in [
        Some(Point::new(450.0, 300.0)),
        Some(Point::new(5.0, 700.0)),
        None,
    ] {
        let mut m = started();
        let wake = m.over(next);
        if next.is_none() {
            assert!(wake);
        }
        let step = m.step(0.016, &geo, true);
        assert_eq!(step.strip, Some(Scroll::Stop));
        assert!(!step.wake && !m.scrolling());
    }
    let mut m = DragScroll::new();
    m.over(Some(Point::new(5.0, 300.0)));
    let end = m.step(0.0, &strip(0.0, 600.0, 0.0), true);
    assert_eq!(end.strip, None);
    assert!(!end.wake);

    // Vertical listing autoscroll hits only the hovered column and respects bounds.
    let mut m = DragScroll::new();
    m.over(Some(Point::new(450.0, 635.0)));
    let step = m.step(0.0, &strip(0.0, 0.0, 100.0), true);
    assert!(
        matches!(step.listing, Some((1, Scroll::Glide(y))) if y > 100.0) && step.strip.is_none()
    );
    let mut m = DragScroll::new();
    m.over(Some(Point::new(450.0, 85.0)));
    assert_eq!(m.step(0.0, &strip(0.0, 0.0, 0.0), true).listing, None);

    // Hovered column tracks strip motion under a still pointer and clears on leave.
    let mut m = DragScroll::new();
    m.over(Some(Point::new(250.0, 300.0)));
    assert!(m.hover(&strip(0.0, 600.0, 0.0)) && m.hovered() == Some(0));
    let mut moved = strip(100.0, 600.0, 0.0);
    for c in &mut moved.columns {
        c.left -= 100.0;
        c.right -= 100.0;
    }
    assert!(m.hover(&moved) && m.hovered() == Some(1));
    m.over(None);
    assert!(m.hover(&moved) && m.hovered().is_none());
}
