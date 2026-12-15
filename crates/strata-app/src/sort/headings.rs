// SPDX-License-Identifier: MIT

use strata_components::list_table::{ColumnId, SortDir, SortIntent, SortShown};
use strata_core::model::{SortDirection, SortKey};

use crate::App;

/// The headings that sort, by their column ids (`ListColumnId`'s serde names), and their keys.
const SORTED_BY: [(&str, SortKey); 7] = [
    ("name", SortKey::Name),
    ("size", SortKey::Size),
    ("type", SortKey::Type),
    ("modified", SortKey::Modified),
    ("duration", SortKey::Duration),
    ("dimensions", SortKey::Dimensions),
    ("created", SortKey::Created),
];

/// Whether the List heading `id` sorts.
pub(crate) fn sortable(id: &str) -> bool {
    SORTED_BY.iter().any(|(column, _)| *column == id)
}

pub(crate) fn shown(app: &App) -> Option<SortShown> {
    let depth = app.browser.active_depth()?;
    let prefs = app.browser.column_preferences(depth)?;
    let (column, _) = SORTED_BY.iter().find(|(_, key)| *key == prefs.sort_key)?;
    let dir = match prefs.sort_direction {
        SortDirection::Ascending => SortDir::Ascending,
        SortDirection::Descending => SortDir::Descending,
    };
    Some(SortShown {
        column: ColumnId::new(column),
        dir,
    })
}

/// A heading's click: a newly chosen field sorts in its natural direction, and the sorted
/// one in the direction asked.
pub(crate) fn pressed(app: &mut App, intent: SortIntent) {
    let Some(depth) = app.browser.active_depth() else {
        return;
    };
    let Some((_, key)) = SORTED_BY
        .iter()
        .find(|(column, _)| *column == intent.column.as_str())
    else {
        return;
    };
    let newly_chosen = app
        .browser
        .column_preferences(depth)
        .is_none_or(|prefs| prefs.sort_key != *key);
    let direction = match intent.dir {
        _ if newly_chosen => key.natural_direction(),
        SortDir::Ascending => SortDirection::Ascending,
        SortDir::Descending => SortDirection::Descending,
    };
    app.browser.clone().set_sort(depth, *key, direction);
}
