// SPDX-License-Identifier: MIT

use std::collections::HashMap;

use rune::Tx;
use strata_components::{columns::ColumnSources, contract::EntryId};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{Listings, SPINNER_DELAY};
use crate::{
    listing::{Column, Edit, Load, Row},
    slots::Worn,
};

fn hit_row(id: EntryId, path: &str, name: &str) -> Row {
    let entry = FileEntry {
        location: Location::local(path),
        native_name: name.into(),
        thumbnail_path: None,
        display_name: name.into(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    };
    Row::of_with_id(&entry, id)
}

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

#[test]
fn hit_details_expose_relative_paths_only_on_filtered_recursive_column() {
    let mut listings = Listings::translated(Worn::empty());
    listings
        .columns
        .push(Column::new(Location::local("/tmp/root"), false, None));
    listings
        .columns
        .push(Column::new(Location::local("/tmp/root/alpha"), false, None));

    let id = EntryId::new(42);
    let mut hits = Column::new(Location::local("/tmp/root/alpha"), true, None);
    hits.apply(Edit::Replace(vec![hit_row(
        id,
        "/tmp/root/alpha/nested/report.md",
        "report.md",
    )]));
    hits.set_load(Load::Listed);

    listings.describe_hits(HashMap::from([(id, "nested/report.md".into())]), true);
    listings.show_hits(1, hits);
    assert!(!listings.has_details(0) && listings.detail(0, 0).is_none());
    assert!(listings.has_details(1));
    assert_eq!(listings.detail(1, 0).as_deref(), Some("nested/report.md"));

    // Non-recursive filter suppresses details even when hit rows are shown.
    listings.describe_hits(HashMap::new(), false);
    assert!(!listings.has_details(1) && listings.detail(1, 0).is_none());

    // Recursive flag with no relative paths (non-native parity) keeps details off.
    listings.describe_hits(HashMap::new(), true);
    assert!(!listings.has_details(1) && listings.detail(1, 0).is_none());

    // Taking hits clears both hit_paths and hit_details.
    listings.describe_hits(HashMap::from([(id, "nested/report.md".into())]), true);
    assert!(listings.take_hits().is_some());
    assert!(!listings.has_details(1) && listings.detail(1, 0).is_none());
}

#[test]
fn hits_mut_applies_plugin_sort_updates_and_drop_hits_restores_sorted_column() {
    use crate::listing::PluginSortPlan;
    use crate::plugins::{
        ComposedDirectoryAnnotation, annotations::compose::ComposedItemAnnotation,
    };
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use strata_components::contract::EntrySource;
    use strata_core::model::{NameComparison, SortDirection};
    use strata_plugin_ir::ColumnCell;

    let mut listings = Listings::translated(Worn::empty());
    let mut base = Column::new(Location::local("/tmp/repo"), false, None);
    base.apply(Edit::Replace(vec![
        hit_row(EntryId::new(1), "/tmp/repo/a.rs", "a.rs"),
        hit_row(EntryId::new(2), "/tmp/repo/z.rs", "z.rs"),
    ]));
    base.set_load(Load::Listed);
    listings.columns.push(base);

    let mut hits = Column::new(Location::local("/tmp/repo"), false, None);
    hits.apply(Edit::Replace(vec![
        hit_row(EntryId::new(1), "/tmp/repo/a.rs", "a.rs"),
        hit_row(EntryId::new(2), "/tmp/repo/z.rs", "z.rs"),
    ]));
    hits.set_load(Load::Listed);
    listings.show_hits(0, hits);

    let col_id = "plugin:strata.git-status:status";
    let mut cells = BTreeMap::new();
    cells.insert(
        col_id.to_owned(),
        ColumnCell {
            text: "Conflict".into(),
            tone: None,
            muted: false,
            mono: false,
            sort_rank: Some(70.0),
            sort_text: None,
        },
    );
    let mut items = BTreeMap::new();
    items.insert(
        "z.rs".to_owned(),
        ComposedItemAnnotation {
            cells,
            ..ComposedItemAnnotation::default()
        },
    );
    let plan = PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Descending,
        default_sort_rank: Some(20.0),
        folders_first: false,
        name_comparison: NameComparison::default(),
        annotation: Some(Arc::new(ComposedDirectoryAnnotation {
            columns: Vec::new(),
            header_badges: Vec::new(),
            items,
        })),
    };

    listings.columns[0].set_plugin_sort(Some(plan.clone()));
    listings
        .hits_mut(0)
        .expect("hits")
        .set_plugin_sort(Some(plan));
    assert_eq!(listings.shown(0).unwrap().entry(0).name, "z.rs");
    assert_eq!(listings.shown(0).unwrap().entry(1).name, "a.rs");

    assert_eq!(listings.drop_hits(), Some(0));
    assert_eq!(listings.shown(0).unwrap().entry(0).name, "z.rs");
    assert_eq!(listings.shown(0).unwrap().entry(1).name, "a.rs");
}
