// SPDX-License-Identifier: MIT

use std::cell::Cell;

use super::{presses_elsewhere, sway::Area};

#[test]
fn only_a_press_another_client_takes_starts_its_drag() {
    let win = Area {
        x: 0.0,
        y: 0.0,
        width: 1200.0,
        height: 760.0,
    };
    for (what, window, at, taken, elsewhere, waited) in [
        ("inside", Some(win), (600, 400), true, false, true),
        ("inside slow", Some(win), (600, 400), false, false, true),
        ("corner", Some(win), (0, 0), true, false, true),
        (
            "past right edge",
            Some(win),
            (1200, 400),
            false,
            true,
            false,
        ),
        ("drag source", Some(win), (1320, 800), false, true, false),
        ("unknown taken", None, (600, 400), true, false, true),
        ("unknown not taken", None, (1320, 800), false, true, true),
    ] {
        let asked = Cell::new(false);
        let res = presses_elsewhere(window, at, || {
            asked.set(true);
            taken
        });
        assert_eq!((res, asked.get()), (elsewhere, waited), "{what}");
    }
}
