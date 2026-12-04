// SPDX-License-Identifier: MIT

use super::Echoes;

#[test]
fn echoes_track_dropped_vs_accepted_writes_in_order() {
    let mut e = Echoes::default();
    assert!(!e.done(3));
    e.arm(3);
    assert!(e.done(3) && !e.done(3) && e.was_dropped(3));

    // Selection before sync accepts; prior selection does not satisfy a later arm.
    let mut e = Echoes::default();
    e.arm(1);
    e.selection();
    e.arm(2);
    assert!(!e.done(1) && !e.was_dropped(1));
    assert!(e.done(2) && e.was_dropped(2) && !e.was_dropped(99));

    // Two writes in flight: even two selection events before first sync only answer the first.
    for extra_sel in [false, true] {
        let mut e = Echoes::default();
        e.arm(1);
        e.arm(2);
        e.selection();
        if extra_sel {
            e.selection();
        }
        assert!(!e.done(1) && e.done(2));
    }
}
