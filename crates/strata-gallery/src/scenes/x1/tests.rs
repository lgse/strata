// SPDX-License-Identifier: MIT

use strata_kit::overrides::Overrides;

use super::reload::{Change, Debounce, SETTLE};
use super::{FILE, FILE_BROKEN};

#[test]
fn debounce_and_change_detection_track_file_edits() {
    let file = Overrides::from_bytes(FILE.as_bytes());
    let broken = Overrides::from_bytes(FILE_BROKEN.as_bytes());
    let none = Overrides::default();
    assert!(file.errors().is_empty() && broken.errors().len() == 1);

    let mut d = Debounce::default();
    d.changed(1.0);
    d.changed(1.05);
    assert!(!d.take_due(1.0 + SETTLE) && d.take_due(1.05 + SETTLE) && !d.take_due(2.0));
    d.changed(3.0);
    assert!(d.take_due(3.1));

    for (a, ap, b, bp, want) in [
        (&file, true, &file, true, Change::Nothing),
        (&none, false, &none, true, Change::Presence),
        (&none, true, &none, false, Change::Presence),
        (&file, true, &none, false, Change::Look),
        (&file, true, &broken, true, Change::Look),
    ] {
        assert_eq!(Change::of(a, ap, b, bp), want);
    }
}
