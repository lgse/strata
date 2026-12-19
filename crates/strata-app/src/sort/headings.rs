// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::list_table::{ColumnId, SortDir, SortIntent, SortShown};
use strata_core::model::{SortDirection, SortKey};

use super::plugin;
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
    if let Some(active) = plugin::active_for(app, depth) {
        return Some(SortShown {
            column: active.column_id.clone(),
            dir: match active.direction {
                SortDirection::Ascending => SortDir::Ascending,
                SortDirection::Descending => SortDir::Descending,
            },
        });
    }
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

/// A heading's click: activates/flips a plugin column sort or sorts the browser by a built-in field.
pub(crate) fn pressed(app: &mut App, intent: SortIntent, tx: &mut Tx) {
    let Some(depth) = app.browser.active_depth() else {
        return;
    };
    let direction = match intent.dir {
        SortDir::Ascending => SortDirection::Ascending,
        SortDir::Descending => SortDirection::Descending,
    };
    if intent.column.as_str().starts_with("plugin:") {
        let target = app
            .list
            .plugin_columns()
            .iter()
            .find(|col| col.sortable && col.column_id == intent.column.as_str())
            .cloned()
            .or_else(|| {
                plugin::sortable_columns_for(app, depth)
                    .into_iter()
                    .find(|col| col.column_id == intent.column.as_str())
            });
        if let Some(col) = target {
            plugin::activate(app, depth, &col, direction, tx);
        }
        return;
    }
    let Some((_, key)) = SORTED_BY
        .iter()
        .find(|(column, _)| *column == intent.column.as_str())
    else {
        return;
    };
    let newly_chosen = plugin::active_for(app, depth).is_some()
        || app
            .browser
            .column_preferences(depth)
            .is_none_or(|prefs| prefs.sort_key != *key);
    let direction = if newly_chosen {
        key.natural_direction()
    } else {
        direction
    };
    plugin::clear_at(app, depth, tx);
    app.browser.clone().set_sort(depth, *key, direction);
}
