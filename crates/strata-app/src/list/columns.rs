// SPDX-License-Identifier: MIT

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use rune::Align;
use strata_components::{
    collection::element::RowCx,
    list_table::{
        Cell, Column as TableColumn, ColumnId, ColumnLayout, ColumnWidths, LayoutChange, LayoutWhy,
        ListTableLabels, SortDir,
    },
};
use strata_core::{i18n::tr, model::SortKey};
use strata_desktop::settings::{
    ListColumnId, ListColumns, Preferences, default_list_column_order, plugins::PluginsConfig,
    sanitize_list_column_order, sanitize_list_hidden_columns,
};
use strata_plugin_ir::{ColumnAlign, ColumnSortDir};

use crate::{
    App, details,
    fills::Details,
    listing::{Column, Row},
    plugins::ComposedColumn,
    shell,
};

/// The id a column is saved by (`ListColumnId`'s serde name).
fn id(column: ListColumnId) -> ColumnId {
    ColumnId::new(match column {
        ListColumnId::Name => "name",
        ListColumnId::Mode => "mode",
        ListColumnId::Size => "size",
        ListColumnId::Type => "type",
        ListColumnId::Modified => "modified",
        ListColumnId::Duration => "duration",
        ListColumnId::Dimensions => "dimensions",
        ListColumnId::Created => "created",
    })
}

fn saved(id: &ColumnId) -> Option<ListColumnId> {
    ListColumnId::ALL
        .into_iter()
        .find(|column| self::id(*column) == *id)
}

pub(super) fn skeleton_bar_width(column_id: &str) -> f32 {
    match saved(&ColumnId::new(column_id)) {
        Some(ListColumnId::Name) => strata_components::skeleton::LIST_NAME_MAX_WIDTH,
        Some(ListColumnId::Mode) => 60.0,
        Some(ListColumnId::Size) => 38.0,
        Some(ListColumnId::Type) => 56.0,
        Some(ListColumnId::Modified | ListColumnId::Created) => 94.0,
        Some(ListColumnId::Duration | ListColumnId::Dimensions) => 55.0,
        None => 56.0,
    }
}

pub(super) fn fill_details(layout: &ColumnLayout) -> Details {
    let media = ListColumnId::ALL.into_iter().any(|column| {
        column
            .definition()
            .sort_key
            .is_some_and(SortKey::uses_media_metadata)
            && layout.is_visible(&id(column))
    });
    if media {
        Details::All
    } else {
        Details::Folders
    }
}

/// The headings, translated once: the language changes only on restart.
pub(super) struct Headings([String; ListColumnId::ALL.len()]);

pub(super) fn menu_labels() -> ListTableLabels {
    let mut labels = ListTableLabels::default();
    labels.button = tr("Columns");
    labels.heading = tr("COLUMNS");
    labels.fixed = Some(tr("The Name column cannot be hidden"));
    labels.reset = tr("Reset to default columns");
    labels.sorted_ascending = tr("Sorted ascending");
    labels.sorted_descending = tr("Sorted descending");
    labels
}

impl Headings {
    pub(super) fn translated() -> Self {
        Self(ListColumnId::ALL.map(|column| tr(column.title())))
    }
}

fn row<'a>(app: &'a App, rcx: &RowCx<'_>) -> Option<&'a Row> {
    app.list.single.pane.listing()?.row_at(rcx.index)
}

fn mode(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::mode_cell(row.facts()));
    Cell::text(text.unwrap_or_default())
}

fn size(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::size_cell(row.is_folder(), row.facts()));
    Cell::text(text.unwrap_or_default())
}

fn kind(app: &App, rcx: &RowCx<'_>) -> Cell {
    let listing = app.list.single.pane.listing();
    let text = listing.and_then(|listing| {
        let row = listing.row_at(rcx.index)?;
        Some(details::type_cell(
            listing.location(),
            row.entry_kind(),
            rcx.entry.shown_name(),
        ))
    });
    Cell::text(text.unwrap_or_default())
}

fn modified(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::modified_cell(row.facts()));
    Cell::text(text.unwrap_or_default())
}

fn duration(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::duration_cell(row.is_folder(), row.facts()));
    Cell::text(text.unwrap_or_default())
}

fn dimensions(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::dimensions_cell(row.is_folder(), row.facts()));
    Cell::text(text.unwrap_or_default())
}

fn created(app: &App, rcx: &RowCx<'_>) -> Cell {
    let text = row(app, rcx).map(|row| details::created_cell(row.facts()));
    Cell::text(text.unwrap_or_default())
}

/// The text of each visible non-name column for row `index`, with the column's id (for the ghost).
pub(crate) fn cell_texts(
    app: &App,
    listing: &Column,
    index: usize,
    name: &str,
) -> Vec<(String, String)> {
    let Some(row) = listing.row_at(index) else {
        return Vec::new();
    };
    let facts = row.facts();
    let item_ann = app
        .plugins
        .annotation_for(listing.location())
        .and_then(|ann| ann.items.get(row.native_name()));
    app.list
        .layout
        .visible()
        .filter_map(|column| {
            let text = match saved(column) {
                Some(ListColumnId::Name) => return None,
                Some(ListColumnId::Mode) => details::mode_cell(facts),
                Some(ListColumnId::Size) => details::size_cell(row.is_folder(), facts),
                Some(ListColumnId::Type) => {
                    details::type_cell(listing.location(), row.entry_kind(), name)
                }
                Some(ListColumnId::Modified) => details::modified_cell(facts),
                Some(ListColumnId::Duration) => details::duration_cell(row.is_folder(), facts),
                Some(ListColumnId::Dimensions) => details::dimensions_cell(row.is_folder(), facts),
                Some(ListColumnId::Created) => details::created_cell(facts),
                None if column.as_str().starts_with("plugin:") => item_ann
                    .and_then(|item| item.cells.get(column.as_str()))
                    .map(|cell| cell.text.clone())
                    .unwrap_or_default(),
                None => return None,
            };
            Some((column.as_str().to_owned(), text))
        })
        .collect()
}

pub(super) fn cells_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    row(app, rcx).map(Row::facts).hash(&mut hasher);
    app.list
        .single
        .pane
        .listing()
        .map_or(0, |listing| app.plugins.annotation_rev(listing.location()))
        .hash(&mut hasher);
    app.list.date_format.as_str().hash(&mut hasher);
    if app.list.relative_dates {
        app.list.dates.epoch().hash(&mut hasher);
    }
    hasher.finish()
}

pub(super) fn row_tooltip(
    _: &App,
    rcx: &RowCx<'_>,
    truncated: &dyn Fn() -> bool,
) -> Option<String> {
    details::entry_tooltip_text(rcx.entry.shown_name(), truncated(), None)
}

fn build_column(column: ListColumnId, title: String) -> TableColumn<App> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "column widths are small point counts"
    )]
    let (width, min_width) = {
        let def = column.definition();
        (def.width as f32, def.min_width as f32)
    };
    let table_column = match column {
        ListColumnId::Name => TableColumn::primary("name", title),
        ListColumnId::Mode => TableColumn::new("mode", title, mode),
        ListColumnId::Size => TableColumn::new("size", title, size),
        ListColumnId::Type => TableColumn::new("type", title, kind),
        ListColumnId::Modified => TableColumn::new("modified", title, modified),
        ListColumnId::Duration => TableColumn::new("duration", title, duration),
        ListColumnId::Dimensions => TableColumn::new("dimensions", title, dimensions),
        ListColumnId::Created => TableColumn::new("created", title, created),
    }
    .width(width)
    .min(min_width);
    if crate::sort::headings::sortable(table_column.id().as_str()) {
        table_column.sortable()
    } else {
        table_column
    }
}

pub(super) fn columns_for(app: &App) -> Vec<TableColumn<App>> {
    let mut cols: Vec<TableColumn<App>> = ListColumnId::ALL
        .into_iter()
        .zip(app.list.headings.0.iter())
        .map(|(column, title)| build_column(column, title.clone()))
        .collect();
    for plugin_col in &app.list.plugin_columns {
        cols.push(build_plugin_column(plugin_col));
    }
    cols
}

fn build_plugin_column(col: &ComposedColumn) -> TableColumn<App> {
    let col_id = col.column_id.clone();
    #[expect(
        clippy::cast_precision_loss,
        reason = "column widths are small point counts"
    )]
    let (width, min_width) = (col.width as f32, col.min_width as f32);
    let align = match col.align {
        ColumnAlign::Start => Align::Start,
        ColumnAlign::Center => Align::Center,
        ColumnAlign::End => Align::End,
    };
    let default_sort_dir = match col.default_sort_dir {
        ColumnSortDir::Asc => SortDir::Ascending,
        ColumnSortDir::Desc => SortDir::Descending,
    };
    let table_column = TableColumn::new(&col.column_id, col.title.clone(), move |app, rcx| {
        plugin_cell(app, rcx, &col_id)
    })
    .width(width)
    .min(min_width)
    .align(align)
    .default_sort_dir(default_sort_dir);
    if col.sortable {
        table_column.sortable()
    } else {
        table_column
    }
}

fn plugin_cell(app: &App, rcx: &RowCx<'_>, col_id: &str) -> Cell {
    let data = app
        .list
        .single
        .pane
        .listing()
        .and_then(|listing| crate::plugins::annotations::ui::item_at(app, listing, rcx.index))
        .and_then(|item| item.cells.get(col_id));
    let Some(data) = data else {
        return Cell::text("");
    };
    let mut cell = Cell::text(data.text.clone());
    if data.mono {
        cell = cell.mono();
    }
    if data.muted {
        cell = cell.muted();
    }
    if let Some(color) = crate::plugins::annotations::ui::resolve_tone_or_color(
        &app.look,
        data.color.as_deref(),
        data.tone,
    ) {
        cell = cell.semantic_color(color);
    }
    cell
}

pub(super) fn layout(settings: &Preferences) -> ColumnLayout {
    layout_of(
        &settings.list_column_order,
        &settings.list_hidden_columns,
        &settings.list_shown_columns,
    )
}

/// Computes the effective List layout by merging built-in preferences with active plugin columns
/// and their `plugins.toml` overrides (`visible` and `after` anchor).
pub(super) fn effective_layout(
    settings: &Preferences,
    plugin_columns: &[ComposedColumn],
    plugins_config: &PluginsConfig,
) -> ColumnLayout {
    let builtin = layout(settings);
    merge_layout(&builtin, plugin_columns, plugins_config)
}

pub(super) fn merge_layout(
    builtin: &ColumnLayout,
    plugin_columns: &[ComposedColumn],
    plugins_config: &PluginsConfig,
) -> ColumnLayout {
    if plugin_columns.is_empty() {
        return builtin.clone();
    }
    let mut ordered_plugins: Vec<&ComposedColumn> = plugin_columns.iter().collect();
    ordered_plugins.sort_by(|a, b| {
        (
            Reverse(a.plugin_priority),
            a.plugin_id.as_str(),
            a.col_key.as_str(),
        )
            .cmp(&(
                Reverse(b.plugin_priority),
                b.plugin_id.as_str(),
                b.col_key.as_str(),
            ))
    });

    let mut placed: Vec<ColumnId> = builtin.order().to_vec();
    let mut hidden: HashSet<ColumnId> = builtin.hidden().cloned().collect();
    let mut pending: Vec<(&ComposedColumn, String)> = Vec::with_capacity(ordered_plugins.len());
    for col in &ordered_plugins {
        let ov = plugins_config.column_override(&col.plugin_id, &col.col_key);
        let visible = ov.and_then(|o| o.visible).unwrap_or(col.auto_show);
        if !visible {
            hidden.insert(ColumnId::new(&col.column_id));
        }
        let after = ov
            .and_then(|o| o.after.as_deref())
            .unwrap_or(col.default_after.as_str())
            .to_owned();
        pending.push((col, after));
    }
    place_plugin_columns(&mut placed, pending);

    let mut defaults: Vec<ColumnId> = ListColumnId::ALL.into_iter().map(id).collect();
    for col in &ordered_plugins {
        defaults.push(ColumnId::new(&col.column_id));
    }
    ColumnLayout::normalize(
        &defaults,
        Some(&id(ListColumnId::Name)),
        placed.iter().map(ColumnId::as_str),
        hidden.iter().map(ColumnId::as_str),
    )
}

fn place_plugin_columns(placed: &mut Vec<ColumnId>, mut pending: Vec<(&ComposedColumn, String)>) {
    let mut tail_for_anchor: HashMap<String, ColumnId> = HashMap::new();
    while !pending.is_empty() {
        let before = pending.len();
        let mut remaining = Vec::new();
        for (col, after) in pending {
            if !try_place_column(placed, &mut tail_for_anchor, col, &after) {
                remaining.push((col, after));
            }
        }
        if remaining.len() == before {
            for (col, _) in remaining {
                if !try_place_column(placed, &mut tail_for_anchor, col, &col.default_after)
                    && !try_place_column(placed, &mut tail_for_anchor, col, "name")
                {
                    placed.push(ColumnId::new(&col.column_id));
                }
            }
            break;
        }
        pending = remaining;
    }
}

fn try_place_column(
    placed: &mut Vec<ColumnId>,
    tail_for_anchor: &mut HashMap<String, ColumnId>,
    col: &ComposedColumn,
    anchor: &str,
) -> bool {
    let col_id = ColumnId::new(&col.column_id);
    let insert_at = if anchor.is_empty() {
        tail_for_anchor
            .get("")
            .and_then(|prev| placed.iter().position(|id| id == prev).map(|p| p + 1))
            .unwrap_or(0)
    } else {
        let target = tail_for_anchor.get(anchor).map_or(anchor, ColumnId::as_str);
        let Some(pos) = placed.iter().position(|id| id.as_str() == target) else {
            return false;
        };
        pos + 1
    };
    placed.insert(insert_at, col_id.clone());
    tail_for_anchor.insert(anchor.to_owned(), col_id);
    true
}

fn layout_of(
    order: &[ListColumnId],
    hidden: &[ListColumnId],
    shown: &[ListColumnId],
) -> ColumnLayout {
    let defaults: Vec<ColumnId> = ListColumnId::ALL.into_iter().map(id).collect();
    let order: Vec<ColumnId> = order.iter().map(|column| id(*column)).collect();
    let hidden_ids: Vec<ColumnId> = ListColumnId::ALL
        .into_iter()
        .filter(|&column| {
            column != ListColumnId::Name
                && if column.definition().optional {
                    !shown.contains(&column)
                } else {
                    hidden.contains(&column)
                }
        })
        .map(id)
        .collect();
    ColumnLayout::normalize(
        &defaults,
        Some(&id(ListColumnId::Name)),
        order.iter().map(ColumnId::as_str),
        hidden_ids.iter().map(ColumnId::as_str),
    )
}

pub(super) fn widths(settings: &Preferences) -> ColumnWidths {
    settings
        .browser_list_columns
        .as_ref()
        .filter(|saved| saved.is_valid())
        .map_or_else(ColumnWidths::new, widths_of)
}

pub(super) fn chooser_widths(settings: &Preferences) -> ColumnWidths {
    settings
        .chooser_list_columns
        .as_ref()
        .filter(|saved| saved.is_valid())
        .map_or_else(ColumnWidths::new, widths_of)
}

fn widths_of(saved: &ListColumns) -> ColumnWidths {
    #[expect(clippy::cast_precision_loss, reason = "a width in points")]
    let points = |width: i32| width as f32;
    ListColumnId::ALL
        .into_iter()
        .filter_map(|column| Some((column, saved.width(column)?)))
        .fold(ColumnWidths::new(), |widths, (column, width)| {
            widths.with(&id(column), points(width))
        })
}

fn saved_widths(widths: &ColumnWidths) -> ListColumns {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "column widths are small point counts"
    )]
    let width = |column: ListColumnId| {
        widths
            .get(&id(column))
            .unwrap_or(column.definition().width as f32)
            .round() as i32
    };
    ListColumnId::ALL
        .into_iter()
        .filter(|&column| {
            column != ListColumnId::Name || widths.get(&id(ListColumnId::Name)).is_some()
        })
        .map(|column| (column, width(column)))
        .collect()
}

fn updated_set(
    saved: &[ListColumnId],
    belongs: impl Fn(ListColumnId) -> bool,
) -> Vec<ListColumnId> {
    let mut seen = HashSet::new();
    saved
        .iter()
        .copied()
        .chain(ListColumnId::ALL)
        .filter(|&column| belongs(column) && seen.insert(column))
        .collect()
}

pub(super) fn effective_widths(
    settings: &Preferences,
    chooser: bool,
    plugin_columns: &[ComposedColumn],
    plugins_config: &PluginsConfig,
) -> ColumnWidths {
    let base = if chooser {
        chooser_widths(settings)
    } else {
        widths(settings)
    };
    merge_widths(base, plugin_columns, plugins_config)
}

pub(super) fn merge_widths(
    mut widths: ColumnWidths,
    plugin_columns: &[ComposedColumn],
    plugins_config: &PluginsConfig,
) -> ColumnWidths {
    #[expect(clippy::cast_precision_loss, reason = "a width in points")]
    for col in plugin_columns {
        if let Some(w) = plugins_config
            .column_override(&col.plugin_id, &col.col_key)
            .and_then(|o| o.width)
        {
            widths = widths.with(&ColumnId::new(&col.column_id), w as f32);
        }
    }
    widths
}

pub(super) fn keep_layout(app: &mut App, change: LayoutChange) {
    let (order, hidden, shown) = if change.why == LayoutWhy::Reset {
        let active_plugins: Vec<(String, String)> = app
            .list
            .plugin_columns
            .iter()
            .map(|c| (c.plugin_id.clone(), c.col_key.clone()))
            .collect();
        app.plugins
            .service()
            .clear_column_overrides_for(&active_plugins);
        (default_list_column_order(), Vec::new(), Vec::new())
    } else {
        save_plugin_layout_overrides(app, &change);
        let settings = shell::preferences(app);
        let order = sanitize_list_column_order(
            &change
                .layout
                .order()
                .iter()
                .filter_map(saved)
                .collect::<Vec<_>>(),
        );
        let hidden =
            sanitize_list_hidden_columns(&updated_set(&settings.list_hidden_columns, |column| {
                column != ListColumnId::Name
                    && !column.definition().optional
                    && !change.layout.is_visible(&id(column))
            }));
        let shown = updated_set(&settings.list_shown_columns, |column| {
            column.definition().optional && change.layout.is_visible(&id(column))
        });
        (order, hidden, shown)
    };
    let builtin = layout_of(&order, &hidden, &shown);
    let plugins_config = app.plugins.service().plugins_config_snapshot();
    app.list.layout = merge_layout(&builtin, &app.list.plugin_columns, &plugins_config);
    if change.why == LayoutWhy::Reset {
        let chooser = app.browser.is_chooser_mode();
        let settings = shell::preferences(app);
        app.list.widths =
            effective_widths(settings, chooser, &app.list.plugin_columns, &plugins_config);
    }
    app.list.fills.set_details(fill_details(&app.list.layout));
    shell::saved(app).change(|settings| {
        settings.list_column_order = order;
        settings.list_hidden_columns = hidden;
        settings.list_shown_columns = shown;
    });
}

fn save_plugin_layout_overrides(app: &App, change: &LayoutChange) {
    let service = app.plugins.service();
    let order = change.layout.order();
    for col in &app.list.plugin_columns {
        let col_id = ColumnId::new(&col.column_id);
        let before = service
            .column_override(&col.plugin_id, &col.col_key)
            .unwrap_or_default();
        let mut ov = before.clone();
        let is_visible = change.layout.is_visible(&col_id);
        ov.visible = (is_visible != col.auto_show).then_some(is_visible);
        if change.why == LayoutWhy::Reorder
            && let Some(pos) = order.iter().position(|id| *id == col_id)
        {
            let predecessor = if pos == 0 {
                ""
            } else {
                order[pos - 1].as_str()
            };
            ov.after = (predecessor != col.default_after).then(|| predecessor.to_owned());
        }
        if ov != before {
            service.set_column_override(&col.plugin_id, &col.col_key, ov);
        }
    }
}

pub(super) fn keep_widths(app: &mut App, widths: ColumnWidths) {
    let chooser = app.browser.is_chooser_mode();
    save_plugin_width_overrides(app, &widths);
    let saved = Some(saved_widths(&widths)).filter(ListColumns::is_valid);
    let builtin = saved.as_ref().map_or_else(ColumnWidths::new, widths_of);
    let plugins_config = app.plugins.service().plugins_config_snapshot();
    app.list.widths = merge_widths(builtin, &app.list.plugin_columns, &plugins_config);
    shell::saved(app).change(|settings| {
        if chooser {
            settings.chooser_list_columns = saved;
        } else {
            settings.browser_list_columns = saved;
        }
    });
}

fn save_plugin_width_overrides(app: &App, widths: &ColumnWidths) {
    let service = app.plugins.service();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "column widths are small point counts"
    )]
    for col in &app.list.plugin_columns {
        let col_id = ColumnId::new(&col.column_id);
        let Some(width) = widths.get(&col_id) else {
            continue;
        };
        let rounded = width.round() as i32;
        let before = service
            .column_override(&col.plugin_id, &col.col_key)
            .unwrap_or_default();
        let mut ov = before.clone();
        ov.width = (rounded != col.width).then_some(rounded);
        if ov != before {
            service.set_column_override(&col.plugin_id, &col.col_key, ov);
        }
    }
}
