// SPDX-License-Identifier: MIT

use std::time::Duration;

use super::{AUDIO_RAMP, EaseIn, MIN_DURATION_US, VIDEO_RAMP, gain};

#[test]
fn the_curve_rises_evenly_and_lands_softly() {
    assert_eq!(gain(0.0), 0.0);
    assert_eq!(gain(1.0), 1.0);
    assert_eq!(gain(-0.5), 0.0);
    assert_eq!(gain(1.5), 1.0);
    assert!(gain(0.1) < 0.01, "the start is inaudible");
    assert!(gain(0.9) > 0.9, "the landing is nearly complete");
    let mut previous = 0.0;
    for step in 1..=100 {
        let value = gain(f64::from(step) / 100.0);
        assert!(value >= previous, "monotonic at step {step}");
        previous = value;
    }
    assert!(
        gain(0.5) - gain(0.4) > gain(0.1),
        "most of the rise happens in the middle"
    );
}

#[test]
fn settle_bypasses_short_or_silent_clips_and_keeps_long_or_unknown_clips_armed() {
    let mut short = EaseIn::default();
    short.arm(VIDEO_RAMP);
    assert!(short.settle(true, Some(MIN_DURATION_US - 1)));
    assert_eq!(short.fade(), 1.0);
    assert!(!short.is_active());

    let mut silent = EaseIn::default();
    silent.arm(VIDEO_RAMP);
    assert!(silent.settle(false, Some(MIN_DURATION_US)));
    assert_eq!(silent.fade(), 1.0);
    assert!(!silent.is_active());

    let mut exact_threshold = EaseIn::default();
    exact_threshold.arm(AUDIO_RAMP);
    assert!(!exact_threshold.settle(true, Some(MIN_DURATION_US)));
    assert_eq!(exact_threshold.fade(), 0.0);
    assert!(exact_threshold.is_active());

    let mut unknown = EaseIn::default();
    unknown.arm(VIDEO_RAMP);
    assert!(!unknown.settle(true, None));
    assert_eq!(unknown.fade(), 0.0);
    assert!(unknown.is_active());
}

#[test]
fn envelope_rises_over_ramp_and_cancel_snaps_to_full_gain() {
    let mut ease = EaseIn::default();
    ease.arm(Duration::from_millis(500));
    assert!(!ease.settle(true, Some(15_000_000)));
    ease.start(10.0);
    assert!(ease.is_rising());
    assert_eq!(ease.fade(), 0.0);

    assert!(ease.advance(10.25));
    assert!((ease.fade() - gain(0.5) as f32).abs() < 1e-6);
    assert!(ease.is_rising());

    assert!(ease.advance(10.5));
    assert_eq!(ease.fade(), 1.0);
    assert!(!ease.is_active());
    assert!(!ease.is_rising());

    let mut cancelled = EaseIn::default();
    cancelled.arm(VIDEO_RAMP);
    cancelled.start(2.0);
    assert!(cancelled.advance(2.2));
    assert!(cancelled.fade() < 0.2);
    assert!(cancelled.cancel());
    assert_eq!(cancelled.fade(), 1.0);
    assert!(!cancelled.is_active());
    assert!(!cancelled.advance(2.5));
}
