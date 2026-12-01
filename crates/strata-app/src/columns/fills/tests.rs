// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::ColumnFills;
use crate::fills::{SCROLL_SETTLE as SETTLE, ScrollSettle};

fn first(f: &mut ColumnFills) -> &mut ScrollSettle {
    f.columns[0].settle_mut()
}

#[test]
fn scroll_settle_waits_after_scroll_and_resets_immediately_on_folder_change() {
    let mut fills = ColumnFills::new(true);
    fills.fit(1);

    fills.see(0, 0..10);
    assert_eq!(first(&mut fills).settled(0.0, false), Ok(()));
    fills.see(0, 0..20);
    assert_eq!(first(&mut fills).settled(0.01, false), Ok(()));

    fills.see(0, 5..25);
    assert!(first(&mut fills).settled(1.0, false).is_err());
    assert!(
        first(&mut fills)
            .settled(1.0 + SETTLE / 2.0, false)
            .is_err()
    );
    assert_eq!(
        first(&mut fills).settled(1.0 + SETTLE + 0.001, false),
        Ok(())
    );

    // Visiting a new folder clears pending scroll settle whether range arrives before or after visit.
    for (a, b, range_first, clock) in [("/a", "/b", true, 2.0), ("/c", "/d", false, 3.0)] {
        first(&mut fills).visit(&Location::local(a));
        fills.see(0, 0..10);
        fills.see(0, 40..50);
        assert!(first(&mut fills).settled(clock, false).is_err());
        if range_first {
            fills.see(0, 0..10);
            first(&mut fills).visit(&Location::local(b));
        } else {
            first(&mut fills).visit(&Location::local(b));
            fills.see(0, 0..10);
        }
        assert_eq!(first(&mut fills).settled(clock + 0.01, false), Ok(()));
    }
}
