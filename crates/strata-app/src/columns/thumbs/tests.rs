// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{Sync, Synced};
use crate::fills::SCROLL_SETTLE;

#[test]
fn poll_sync_decisions_and_held_thumb_deferral_lifecycle() {
    let (a, b) = (Location::local("/a"), Location::local("/b"));
    let mut col = Synced::default();
    assert_eq!(col.next(&a, 1, 9, false), Sync::Again);
    assert_eq!(col.next(&a, 1, 9, false), Sync::Nothing);
    assert_eq!(col.next(&a, 2, 9, false), Sync::Again);
    assert_eq!(col.next(&b, 2, 9, false), Sync::Again);
    col.range = Some(3..9);
    assert_eq!(col.next(&b, 2, 9, true), Sync::View(3..9));
    assert_eq!(col.next(&b, 2, 9, true), Sync::Step);
    assert_eq!(col.next(&b, 2, 9, false), Sync::Nothing);
    col.range = Some(0..0);
    assert_eq!(col.next(&b, 2, 9, false), Sync::Nothing);
    col.range = Some(0..0);
    assert_eq!(col.next(&b, 4, 9, false), Sync::Again);
    col.range = Some(0..0);
    assert_eq!(col.next(&b, 5, 0, false), Sync::View(0..0));

    let folder = Location::local("/photos");
    let mut drag = Synced::default();
    drag.see(0..20);
    assert_eq!(drag.settled_for_drag(&folder, 1.0, false), Ok(false));
    drag.see(100..120);
    assert!(drag.is_deferring(true) && drag.settled_for_drag(&folder, 1.05, true).is_err());
    assert_eq!(
        drag.settled_for_drag(&folder, 1.05 + SCROLL_SETTLE + 0.001, true),
        Ok(true)
    );
    assert!(!drag.is_deferring(true));
    drag.see(200..220);
    assert!(drag.is_deferring(true) && drag.settled_for_drag(&folder, 2.0, true).is_err());
    assert_eq!(drag.settled_for_drag(&folder, 2.01, false), Ok(true));
    assert!(!drag.is_deferring(false));
}
