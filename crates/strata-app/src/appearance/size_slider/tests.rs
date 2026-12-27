// SPDX-License-Identifier: MIT

use strata_components::controls::slider::SliderChange::{self, Cancel, Commit, Live};

use super::SizeSlider;

#[test]
fn a_drag_gives_back_the_size_it_found_when_cancelled_or_let_go_where_it_began() {
    type Moves = &'static [(f64, SliderChange, Option<i32>)];
    let drags: [(Option<i32>, i32, Moves); 6] = [
        (None, 18, &[(30.0, Live, Some(30)), (18.0, Cancel, None)]),
        (
            None,
            18,
            &[(30.4, Live, Some(30)), (30.4, Commit, Some(30))],
        ),
        (None, 18, &[(30.0, Live, Some(30)), (18.0, Live, None)]),
        // A size past the slider's range holds the knob at its end.
        (None, 70, &[(30.0, Live, Some(30)), (64.0, Cancel, None)]),
        (
            Some(40),
            40,
            &[(30.0, Live, Some(30)), (40.0, Cancel, Some(40))],
        ),
        // A key's step begins no drag.
        (
            None,
            18,
            &[(20.0, Commit, Some(20)), (18.0, Commit, Some(18))],
        ),
    ];
    for (mut chosen, mut shown, moves) in drags {
        let mut slider = SizeSlider::new((16, 64, 4), shown);
        for &(value, change, expected) in moves {
            chosen = slider.slid(value, change, (chosen, shown));
            shown = value as i32;
            assert_eq!(chosen, expected, "{change:?} at {value}");
        }
    }
}

#[test]
fn a_finished_drag_leaves_nothing_for_the_next_one_to_give_back() {
    let mut slider = SizeSlider::new((16, 64, 4), 18);
    slider.state.hold();
    assert_eq!(slider.slid(30.0, Live, (None, 18)), Some(30));
    assert!(!slider.follow(40), "a held knob stays");

    slider.state = SizeSlider::new((16, 64, 4), 30).state;
    assert!(slider.follow(40));
    assert_eq!(slider.slid(50.0, Live, (Some(40), 40)), Some(50));
    assert_eq!(slider.slid(40.0, Cancel, (Some(50), 50)), Some(40));
}
