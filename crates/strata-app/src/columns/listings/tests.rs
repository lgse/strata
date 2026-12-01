// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::columns::ColumnSources;
use strata_core::model::Location;

use super::{Listings, SPINNER_DELAY};
use crate::{
    listing::{Column, Load},
    slots::Worn,
};

#[test]
fn column_spinner_waits_for_grace_period_unless_explicitly_busy() {
    let mut listings = Listings::translated(Worn::empty());
    listings
        .columns
        .push(Column::new(Location::local("/tmp/slow"), false, None));
    let mut tx = Tx::default();

    assert!(!listings.watch_spinners(1.0, &mut tx) && listings.loading(0) && !listings.spinner(0));
    assert!(!listings.watch_spinners(1.05, &mut tx) && !listings.spinner(0));
    assert!(listings.watch_spinners(1.0 + SPINNER_DELAY.as_secs_f64() + 0.001, &mut tx));
    assert!(listings.spinner(0));

    listings.columns[0].set_load(Load::Listed);
    assert!(!listings.watch_spinners(1.2, &mut tx) && !listings.loading(0) && !listings.spinner(0));

    listings.columns[0].set_busy(true);
    assert!(listings.watch_spinners(1.2, &mut tx) && listings.spinner(0));
}
