// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use strata_core::model::Location;

use super::Ids;

#[test]
fn retain_ids_drops_unreferenced_entries_without_reusing_pruned_ids() {
    let ids = Ids::default();
    let (keep_loc, drop_loc) = (
        Location::local("/tmp/keep.jpg"),
        Location::local("/tmp/drop.jpg"),
    );
    let (keep_id, drop_id) = (ids.of(&keep_loc), ids.of(&drop_loc));

    assert_eq!(ids.retain_ids(&HashSet::from([keep_id])), 1);
    assert_eq!(ids.len(), 1);
    assert_eq!(ids.of(&keep_loc), keep_id);
    let reissued = ids.of(&drop_loc);
    assert!(reissued != drop_id && reissued != keep_id);
}
