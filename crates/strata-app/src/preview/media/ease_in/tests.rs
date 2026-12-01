// SPDX-License-Identifier: MIT

use std::time::Duration;

use super::{AUDIO_RAMP, EaseIn, MIN_DURATION_US, VIDEO_RAMP, gain};

#[test]
fn ease_in_curve_settle_envelope_and_cancel() {
    // Clamped endpoints, soft start/landing, monotonic rise steepest in middle.
    assert_eq!(
        (gain(-0.5), gain(0.0), gain(1.0), gain(1.5)),
        (0.0, 0.0, 1.0, 1.0)
    );
    assert!(gain(0.1) < 0.01 && gain(0.9) > 0.9 && gain(0.5) - gain(0.4) > gain(0.1));
    let mut prev = 0.0;
    for step in 1..=100 {
        let v = gain(f64::from(step) / 100.0);
        assert!(v >= prev);
        prev = v;
    }

    // settle() bypasses short/silent clips and keeps >= MIN_DURATION_US or unknown armed.
    for (ramp, has_audio, dur, bypassed) in [
        (VIDEO_RAMP, true, Some(MIN_DURATION_US - 1), true),
        (VIDEO_RAMP, false, Some(MIN_DURATION_US), true),
        (AUDIO_RAMP, true, Some(MIN_DURATION_US), false),
        (VIDEO_RAMP, true, None, false),
    ] {
        let mut e = EaseIn::default();
        e.arm(ramp);
        assert_eq!(e.settle(has_audio, dur), bypassed);
        assert_eq!(
            (e.fade(), e.is_active()),
            (if bypassed { 1.0 } else { 0.0 }, !bypassed)
        );
    }

    // Envelope rises over ramp and finishes; cancel snaps to full gain.
    let mut e = EaseIn::default();
    e.arm(Duration::from_millis(500));
    assert!(!e.settle(true, Some(15_000_000)));
    e.start(10.0);
    assert!(e.is_rising() && e.fade() == 0.0);
    assert!(e.advance(10.25) && (e.fade() - gain(0.5) as f32).abs() < 1e-6 && e.is_rising());
    assert!(e.advance(10.5) && e.fade() == 1.0 && !e.is_active() && !e.is_rising());

    let mut c = EaseIn::default();
    c.arm(VIDEO_RAMP);
    c.start(2.0);
    assert!(c.advance(2.2) && c.fade() < 0.2 && c.cancel());
    assert_eq!(c.fade(), 1.0);
    assert!(!c.is_active() && !c.advance(2.5));
}
