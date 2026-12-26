// SPDX-License-Identifier: MIT

use super::range::Range;
use super::state::{SliderChange, SliderState};

const KNOB: f32 = 16.0;
const WITHIN: f32 = 12.0;

fn frame() -> Range {
    Range::new(0.0, 12.0, 1.0).page(4.0)
}

fn laid_out(value: f64, range: Range) -> SliderState {
    let mut st = SliderState::new(value, range);
    st.set_width(200.0 + KNOB);
    st
}

#[test]
fn slider_range_drag_snap_and_wheel() {
    let r = Range::new(32.0, 256.0, 16.0);
    assert_eq!(r.stepped(70.0, 1), 80.0);
    assert_eq!(r.stepped(70.0, -1), 64.0);
    assert_eq!(r.stepped(64.0, -2), 32.0);
    let off = Range::new(0.0, 10.0, 3.0);
    assert_eq!(
        (
            off.stepped(9.0, 1),
            off.stepped(10.0, -1),
            off.stepped(0.0, -1)
        ),
        (10.0, 9.0, 0.0)
    );
    let tenths = Range::new(0.0, 1.0, 0.1);
    let v = (0..3).fold(0.0, |v, _| tenths.stepped(v, 1));
    assert!(v == 0.3 && tenths.format(v) == "0.3");
    assert_eq!(
        (frame().page_steps(), tenths.page(0.25).page_steps()),
        (4, 3)
    );

    // Snapping drag, knob grab vs track jump, cancel restore, unmoved noop, free vs snapped.
    let mut st = laid_out(0.0, frame());
    let snaps = [0.0, 4.0];
    assert_eq!(st.press(8.0, KNOB, &snaps, WITHIN, false), None);
    let near = st.x_of(3.6, KNOB);
    assert_eq!(
        st.drag(near, KNOB, &snaps, WITHIN, false),
        Some(SliderChange::Live)
    );
    assert_eq!(st.value(), 4.0);
    let away = st.x_of(2.6, KNOB);
    st.drag(away, KNOB, &snaps, WITHIN, false);
    assert_eq!(st.value(), 3.0);
    assert_eq!(st.release(false), Some(SliderChange::Commit));

    let mut st = laid_out(6.0, frame());
    let c = st.x_of(6.0, KNOB);
    assert_eq!(st.press(c + 7.0, KNOB, &[], WITHIN, false), None);
    st.drag(c + 47.0, KNOB, &[], WITHIN, false);
    assert_eq!(st.value(), 8.0);
    st.release(false);
    let x2 = st.x_of(2.0, KNOB);
    assert_eq!(
        st.press(x2, KNOB, &[], WITHIN, false),
        Some(SliderChange::Live)
    );
    assert_eq!(st.value(), 2.0);

    let mut st = laid_out(5.0, frame());
    let x10 = st.x_of(10.0, KNOB);
    st.press(x10, KNOB, &[], WITHIN, false);
    assert_eq!(st.release(true), Some(SliderChange::Cancel));
    assert_eq!(st.value(), 5.0);
    let c5 = st.x_of(5.0, KNOB);
    st.press(c5, KNOB, &[], WITHIN, false);
    assert_eq!(st.release(false), None);

    for (dec, free, want) in [(1, true, 0.4), (3, true, 0.43), (3, false, 0.4)] {
        let mut s = laid_out(0.0, Range::new(0.0, 1.0, 0.1).decimals(dec));
        let x = s.x_of(0.43, KNOB);
        s.press(x, KNOB, &[], WITHIN, free);
        assert_eq!(s.value(), want);
    }

    // Wheel, jump_to_end, and set.
    let mut w = SliderState::new(64.0, r);
    assert!(!w.wheel(30.0, true, 1.0) && w.wheel(30.0, true, 1.0) && w.value() == 65.0);
    assert!(w.wheel(-1.0, false, 1.0) && w.value() == 64.0 && !w.wheel(0.0, false, 1.0));
    let mut j = SliderState::new(0.0, frame());
    assert!(!j.jump_to_end(false) && j.jump_to_end(true) && j.value() == 12.0);
    assert!(j.set(4.0) && !j.set(4.0));
}
