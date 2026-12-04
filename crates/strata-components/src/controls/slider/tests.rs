// SPDX-License-Identifier: MIT

use rune::{Env, Runtime, col, row};
use strata_kit::look::{Look, LookParams};

use super::range::Range;
use super::state::{SliderChange, SliderState};
use super::view::{Slider, Snap, fit_label_widths};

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
fn slider_range_drag_snap_wheel_and_snap_label_layout() {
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

    // Wheel, jump_to_end, set, and fit_label_widths.
    let mut w = SliderState::new(64.0, r);
    assert!(!w.wheel(30.0, true, 1.0) && w.wheel(30.0, true, 1.0) && w.value() == 65.0);
    assert!(w.wheel(-1.0, false, 1.0) && w.value() == 64.0 && !w.wheel(0.0, false, 1.0));
    let mut j = SliderState::new(0.0, frame());
    assert!(!j.jump_to_end(false) && j.jump_to_end(true) && j.value() == 12.0);
    assert!(j.set(4.0) && !j.set(4.0));

    assert_eq!(
        fit_label_widths(&[130.0, 130.0], 272.0, 8.0),
        (vec![130.0, 130.0], 8.0)
    );
    assert_eq!(
        fit_label_widths(&[252.0, 252.0], 372.0, 8.0),
        (vec![182.0, 182.0], 8.0)
    );
    let (tiny, tgap) = fit_label_widths(&[120.0, 80.0], 5.0, 8.0);
    assert!(tiny.iter().sum::<f32>() + tgap <= 5.0);

    // Mounted snap labels widen auto container and clamp without overflow under max_w.
    struct Host {
        slider: SliderState,
        look: Look,
        max_w: Option<f32>,
    }
    let look = Look::fallback(true).with_params(&LookParams {
        text_size: 24,
        ..LookParams::default()
    });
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
        if let Some(w) = h.max_w {
            card = card.max_w(w);
        }
        row().w_full().h_full().items_start().child(card)
    };
    let mut rt = Runtime::new(
        Host {
            slider: SliderState::new(0.0, frame()),
            look,
            max_w: None,
        },
        view,
        (800.0, 300.0),
        Env::new(true, 1.0),
    );
    rt.settle_all();
    for _ in 0..4 {
        rt.frame(0.0);
    }
    let rect = |rt: &Runtime<Host>, k: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(k))
            .unwrap()
            .rect
    };
    let (card, s0, s1) = (
        rect(&rt, "card"),
        rect(&rt, "density-snap-0"),
        rect(&rt, "density-snap-1"),
    );
    assert!(
        card[2] > 260.0
            && s1[0] - (s0[0] + s0[2]) >= 7.99
            && s1[0] + s1[2] <= card[0] + card[2] + 0.5
    );

    rt.update(|h: &mut Host, _| h.max_w = Some(180.0));
    for _ in 0..4 {
        rt.frame(0.0);
    }
    let (card, sl, s0, s1) = (
        rect(&rt, "card"),
        rect(&rt, "density"),
        rect(&rt, "density-snap-0"),
        rect(&rt, "density-snap-1"),
    );
    assert!(card[2] <= 180.5 && sl[2] <= 180.5 && s1[0] - (s0[0] + s0[2]) >= 7.99);
    for el in rt
        .elements()
        .into_iter()
        .filter(|e| e.text.is_some() && e.rect[2] > 0.0)
    {
        assert!(el.rect[0] >= card[0] - 0.5 && el.rect[0] + el.rect[2] <= card[0] + card[2] + 0.5);
    }
}
