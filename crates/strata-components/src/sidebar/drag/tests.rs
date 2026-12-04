// SPDX-License-Identifier: MIT

use super::{Landing, RowDrag, Rows, landing, past_threshold};

const ROWS: Rows = Rows {
    height: 24.0,
    pitch: 26.0,
};

const fn row(index: usize, after: bool) -> Option<Landing> {
    Some(Landing::Row { index, after })
}

#[test]
fn landing_resolves_row_halves_gaps_and_out_of_bounds() {
    for (from, count, along, expected, place) in [
        (2, 3, -30.0, row(1, false), Some(1)),
        (2, 3, -20.0, row(1, true), Some(2)),
        (2, 3, -26.0, row(1, true), Some(2)),
        (2, 3, -13.0, Some(Landing::Gap(2)), Some(2)),
        (2, 3, -39.0, Some(Landing::Gap(1)), Some(1)),
        (0, 3, 39.0, Some(Landing::Gap(2)), Some(1)),
        (0, 3, 30.0, row(1, true), Some(1)),
        (0, 3, 20.0, row(1, false), Some(0)),
        (0, 3, -13.0, Some(Landing::Gap(0)), Some(0)),
        (0, 3, 65.0, Some(Landing::Gap(3)), Some(2)),
        (1, 3, 0.0, row(1, true), Some(1)),
        (2, 3, -70.0, None, None),
        (0, 3, 75.0, None, None),
        (0, 1, 40.0, None, None),
    ] {
        let landed = landing(from, count, along, ROWS);
        assert_eq!(landed, expected, "from={from} count={count} along={along}");
        assert_eq!(landed.map(|l| l.place(from, count)), place);
    }
}

#[test]
fn threshold_and_cancelled_row_drag() {
    for (dx, dy, want) in [
        (6.0, 6.0, false),
        (8.0, 0.0, false),
        (0.0, -8.0, false),
        (8.5, 0.0, true),
        (0.0, -9.0, true),
    ] {
        assert_eq!(past_threshold(dx, dy), want, "({dx}, {dy})");
    }

    let mut drag = RowDrag::new();
    drag.press(1);
    drag.cancel();
    assert_eq!(drag.dragging(), None);
    assert_eq!(drag.end(false), Some((1, None)));
    assert_eq!(drag.end(false), None);
    drag.cancel();
    assert_eq!(drag.end(false), None);
}
