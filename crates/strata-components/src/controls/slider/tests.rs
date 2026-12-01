// SPDX-License-Identifier: MIT

use rune::{Env, Runtime, col, row};
use strata_kit::look::{Look, LookParams};

use super::range::Range;
use super::state::{SliderChange, SliderState};
use super::view::{Slider, Snap, fit_label_widths};

/// Strata's Frame density: 0–12 px, step 1, page 4, Compact 0 and Airy 4.
fn frame() -> Range {
    Range::new(0.0, 12.0, 1.0).page(4.0)
}

const KNOB: f32 = 16.0;
const WITHIN: f32 = 12.0;

/// A slider laid out 216 pt wide: 200 pt of travel, so 1 px of value is 16.7 pt.
fn laid_out(value: f64, range: Range) -> SliderState {
    let mut st = SliderState::new(value, range);
    st.set_width(200.0 + KNOB);
    st
}

#[test]
fn a_step_from_between_grid_points_lands_on_the_next_one_that_way() {
    let r = Range::new(32.0, 256.0, 16.0);
    assert_eq!(r.stepped(70.0, 1), 80.0);
    assert_eq!(r.stepped(70.0, -1), 64.0);
    assert_eq!(r.stepped(64.0, 1), 80.0, "on the grid, one whole step");
    assert_eq!(r.stepped(64.0, -2), 32.0);
}

#[test]
fn steps_stop_at_the_ends_and_reach_a_max_off_the_grid() {
    let r = Range::new(0.0, 10.0, 3.0);
    assert_eq!(r.stepped(9.0, 1), 10.0, "the last step reaches the max");
    assert_eq!(r.stepped(10.0, -1), 9.0, "and back down to the grid");
    assert_eq!(r.stepped(10.0, 5), 10.0);
    assert_eq!(r.stepped(0.0, -1), 0.0);
}

#[test]
fn tenths_step_without_float_noise() {
    let r = Range::new(0.0, 1.0, 0.1);
    let v = (0..3).fold(0.0, |v, _| r.stepped(v, 1));
    assert_eq!(v, 0.3);
    assert_eq!(r.format(v), "0.3");
}

#[test]
fn a_page_is_whole_steps() {
    assert_eq!(frame().page_steps(), 4);
    assert_eq!(
        Range::new(0.0, 200.0, 10.0).page_steps(),
        10,
        "ten steps by default"
    );
    assert_eq!(Range::new(0.0, 1.0, 0.1).page(0.25).page_steps(), 3);
}

#[test]
fn a_drag_near_a_snap_point_lands_on_it() {
    let mut st = laid_out(0.0, frame());
    let snaps = [0.0, 4.0];
    // Grab the knob at its centre (x 8), then drag to 3.6 px: 8 pt short of Airy's tick.
    assert_eq!(
        st.press(8.0, KNOB, &snaps, WITHIN, false),
        None,
        "grabbing the knob moves nothing"
    );
    let near = st.x_of(3.6, KNOB);
    assert_eq!(
        st.drag(near, KNOB, &snaps, WITHIN, false),
        Some(SliderChange::Live)
    );
    assert_eq!(st.value(), 4.0);
    // 2.6 px is 23 pt from Airy and 43 pt from Compact: the grid's nearest point.
    st.drag(st.x_of(2.6, KNOB), KNOB, &snaps, WITHIN, false);
    assert_eq!(st.value(), 3.0);
    assert_eq!(st.release(false), Some(SliderChange::Commit));
    assert!(!st.dragging());
}

#[test]
fn a_press_on_the_track_jumps_and_one_on_the_knob_keeps_its_grab() {
    let mut st = laid_out(6.0, frame());
    let centre = st.x_of(6.0, KNOB);
    assert_eq!(st.press(centre + 7.0, KNOB, &[], WITHIN, false), None);
    st.drag(centre + 47.0, KNOB, &[], WITHIN, false);
    assert_eq!(st.value(), 8.0);
    st.release(false);
    // Off the knob, the press itself moves it there.
    assert_eq!(
        st.press(st.x_of(2.0, KNOB), KNOB, &[], WITHIN, false),
        Some(SliderChange::Live)
    );
    assert_eq!(st.value(), 2.0);
}

#[test]
fn a_cancelled_drag_puts_the_value_back() {
    let mut st = laid_out(5.0, frame());
    st.press(st.x_of(10.0, KNOB), KNOB, &[], WITHIN, false);
    assert_eq!(st.value(), 10.0);
    assert_eq!(st.release(true), Some(SliderChange::Cancel));
    assert_eq!(st.value(), 5.0);
    // A drag that never moved the value reports nothing either way.
    let c = st.x_of(5.0, KNOB);
    st.press(c, KNOB, &[], WITHIN, false);
    assert_eq!(st.release(true), None);
    st.press(c, KNOB, &[], WITHIN, false);
    assert_eq!(st.release(false), None);
}

#[test]
fn a_free_drag_keeps_values_between_grid_points() {
    let mut st = laid_out(0.0, Range::new(0.0, 1.0, 0.1));
    st.press(st.x_of(0.43, KNOB), KNOB, &[], WITHIN, true);
    assert_eq!(st.value(), 0.4, "kept to the step's decimals");
    let mut st = laid_out(0.0, Range::new(0.0, 1.0, 0.1).decimals(3));
    st.press(st.x_of(0.43, KNOB), KNOB, &[], WITHIN, true);
    assert_eq!(st.value(), 0.43);
    let mut st = laid_out(0.0, Range::new(0.0, 1.0, 0.1).decimals(3));
    st.press(st.x_of(0.43, KNOB), KNOB, &[], WITHIN, false);
    assert_eq!(st.value(), 0.4, "a snapped drag rounds to the grid");
}

#[test]
fn precise_wheel_travel_adds_up_to_whole_notches() {
    let mut st = SliderState::new(64.0, Range::new(32.0, 256.0, 16.0));
    assert!(!st.wheel(30.0, true, 1.0), "30 pt is short of a notch");
    assert!(st.wheel(30.0, true, 1.0));
    assert_eq!(
        st.value(),
        65.0,
        "a notch moves the wheel's amount, off the grid"
    );
    assert!(
        st.wheel(-1.0, false, 1.0),
        "a mouse notch is one whatever its size"
    );
    assert_eq!(st.value(), 64.0);
}

#[test]
fn a_sideways_wheel_moves_nothing() {
    let mut st = SliderState::new(64.0, Range::new(32.0, 256.0, 16.0));
    assert!(!st.wheel(0.0, false, 1.0), "a notch with no vertical part");
    assert!(!st.wheel(0.0, true, 1.0));
    assert_eq!(st.value(), 64.0);
}

#[test]
fn home_end_and_set_report_only_a_move() {
    let mut st = SliderState::new(0.0, frame());
    assert!(!st.jump_to_end(false));
    assert!(st.jump_to_end(true));
    assert_eq!(st.value(), 12.0);
    assert!(st.set(4.0));
    assert!(!st.set(4.0));
}

#[test]
fn fit_label_widths_preserves_full_widths_and_clamps_under_narrow_budget() {
    assert_eq!(
        fit_label_widths(&[130.0, 130.0], 272.0, 8.0),
        (vec![130.0, 130.0], 8.0)
    );

    let (fitted, gap) = fit_label_widths(&[252.0, 252.0], 372.0, 8.0);
    assert_eq!(gap, 8.0);
    assert_eq!(fitted, vec![182.0, 182.0]);
    assert!(fitted.iter().sum::<f32>() + gap <= 372.0);

    let (tiny, tiny_gap) = fit_label_widths(&[120.0, 80.0], 5.0, 8.0);
    assert!(tiny.iter().sum::<f32>() + tiny_gap <= 5.0);
}

#[test]
fn snap_label_reserve_widens_auto_container_and_clamps_without_overflow() {
    struct Host {
        slider: SliderState,
        look: Look,
        max_w: Option<f32>,
    }

    let look = Look::fallback(true).with_params(&LookParams {
        text_size: 24,
        ..LookParams::default()
    });
    let host = Host {
        slider: SliderState::new(0.0, frame()),
        look,
        max_w: None,
    };
    let view = |h: &Host, _: &mut rune::Cx<Host>| {
        let slider = Slider::new(
            "density",
            |h: &Host| &h.slider,
            |h: &mut Host| &mut h.slider,
        )
        .label("Frame")
        .snaps(vec![
            Snap::labelled(0.0, "Компактная"),
            Snap::labelled(4.0, "Просторная"),
        ])
        .build(h, &h.look);
        let mut card = col()
            .key("card")
            .min_w(0.0)
            .items_stretch()
            .instant_changes()
            .child(slider);
        if let Some(max_w) = h.max_w {
            card = card.max_w(max_w);
        }
        row().w_full().h_full().items_start().child(card)
    };

    let mut rt = Runtime::new(host, view, (800.0, 300.0), Env::new(true, 1.0));
    rt.settle_all();
    for _ in 0..4 {
        rt.frame(0.0);
    }

    let el_rect = |rt: &Runtime<Host>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} drawn"))
            .rect
    };

    // Unconstrained auto-sized container widens past 260 px to fit both Russian snap buttons + 8 px gap.
    let card = el_rect(&rt, "card");
    let snap0 = el_rect(&rt, "density-snap-0");
    let snap1 = el_rect(&rt, "density-snap-1");
    assert!(
        card[2] > 260.0,
        "auto container should widen past 260 px for 24 px Russian snap labels: {card:?}"
    );
    assert!(
        snap1[0] - (snap0[0] + snap0[2]) >= 8.0 - 0.01,
        "snap labels must keep >= 8 px gap: snap0={snap0:?} snap1={snap1:?}"
    );
    assert!(
        snap1[0] + snap1[2] <= card[0] + card[2] + 0.5,
        "snap1 {snap1:?} must stay inside card {card:?}"
    );

    // Constrained container narrower than the combined snap labels clamps the slider and labels cleanly.
    rt.update(|h: &mut Host, _| h.max_w = Some(180.0));
    for _ in 0..4 {
        rt.frame(0.0);
    }

    let clamped_card = el_rect(&rt, "card");
    let clamped_slider = el_rect(&rt, "density");
    let clamped_snap0 = el_rect(&rt, "density-snap-0");
    let clamped_snap1 = el_rect(&rt, "density-snap-1");
    assert!(
        clamped_card[2] <= 180.5 && clamped_slider[2] <= 180.5,
        "clamped card {clamped_card:?} and slider {clamped_slider:?} must fit max_w=180"
    );
    assert!(
        clamped_snap1[0] - (clamped_snap0[0] + clamped_snap0[2]) >= 8.0 - 0.01,
        "clamped snap buttons keep >= 8 px gap: snap0={clamped_snap0:?} snap1={clamped_snap1:?}"
    );
    for el in rt.elements() {
        if el.text.is_some() && el.rect[2] > 0.0 {
            assert!(
                el.rect[0] >= clamped_card[0] - 0.5
                    && el.rect[0] + el.rect[2] <= clamped_card[0] + clamped_card[2] + 0.5,
                "clamped snap text {:?} rect {:?} bleeds outside card {clamped_card:?}",
                el.text,
                el.rect
            );
        }
    }
}
