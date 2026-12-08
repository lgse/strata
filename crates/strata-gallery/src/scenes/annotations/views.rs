// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Align, Cx, El, row, text};
use strata_components::collection::element::{Collection, RowCx, RowMarks};
use strata_components::columns::{ColumnsParts, ColumnsPartsMut, ColumnsView};
use strata_components::contract::{EntryId, EntrySource};
use strata_components::footer::{Count, Footer, SortIndicator};
use strata_components::header::{Header, header_pill};
use strata_components::icons_grid::{IconsGrid, IconsParts};
use strata_components::list_table::{
    Cell, Column, ColumnId, ListParts, ListTable, SortDir, SortShown,
};
use strata_components::thumbnails::{CornerBadge, Step, icon_slot};
use strata_kit::icons::IconName;
use strata_plugin_ir::AnnotationTone;

use super::data::{
    item_by_id, resolve_chip, resolve_name_color, resolve_subtle_badge, spec_of, tone_fg,
    tone_header_pill,
};
use crate::Gallery;

pub const LIST_SCOPE: &str = "ann-list";
pub const ICONS_SCOPE: &str = "ann-icons";
pub const COLUMNS_KEY: &str = "ann-columns";

/// Builds the live browser `Header` bar containing interactive and semantic `header_pill` previews.
pub fn build_header_bar(g: &Gallery) -> El {
    let look = g.look();
    let kit = &look.kit;

    let breadcrumb = row()
        .gap(look.space.xs)
        .items_center()
        .child(
            text("projects / strata")
                .key("ann-header-path")
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base),
        )
        .child(
            header_pill(look, "ann-pill-branch", "strata-next")
                .icon(Some(look.icon(IconName::GitBranch)))
                .style(tone_header_pill(look, AnnotationTone::Neutral))
                .accessible("Git branch strata-next")
                .build_interactive(|g: &mut Gallery, _| {
                    g.annotations.status = "Copied: strata-next".to_owned();
                }),
        )
        .child(
            header_pill(look, "ann-pill-merge", "main · merge")
                .icon(Some(look.icon(IconName::Warning)))
                .style(tone_header_pill(look, AnnotationTone::Warning))
                .accessible("Merge in progress on main")
                .build(),
        )
        .child(
            header_pill(look, "ann-pill-sync", "Synced")
                .icon(Some(look.icon(IconName::Check)))
                .style(tone_header_pill(look, AnnotationTone::Success))
                .build(),
        );

    Header::new("ann-header", look).center(breadcrumb).build()
}

/// Builds the live `Footer` bar with `Footer::sort_indicator` (`Sorted by <Column>`).
pub fn build_footer_bar(g: &Gallery) -> Option<El> {
    let d = &g.annotations;
    let total = d.list_source.len();
    let selected = d.list_coll.selection.len();
    let count_text = if selected > 0 {
        format!("{total} items · {selected} selected")
    } else {
        format!("{total} items")
    };
    let field = d.sort_field.label();
    let indicator = SortIndicator {
        prefix: "Sorted by ".to_owned(),
        field: field.to_owned(),
        suffix: String::new(),
        accessible: format!("Sorted by {field}"),
    };
    Footer::<Gallery>::new("ann-footer")
        .count(Some(Count {
            text: count_text.clone(),
            suffix: None,
            description: count_text,
        }))
        .sort_indicator(Some(indicator))
        .build(g, g.look())
}

/// Builds the `ListTable` with semantic `Git status` cells, `CornerBadge::Chip`, and `RowMarks.dimmed`.
pub fn list_table() -> ListTable<Gallery> {
    let columns = vec![
        Column::primary("name", "Name").width(180.0).sortable(),
        Column::new("git-status", "Git status", git_status_cell)
            .width(116.0)
            .min(72.0)
            .sortable()
            .default_sort_dir(SortDir::Descending),
        Column::new("size", "Size", size_cell)
            .width(84.0)
            .min(60.0)
            .align(Align::End),
    ];

    ListTable::new(
        LIST_SCOPE,
        columns,
        |g: &Gallery| ListParts {
            source: &g.annotations.list_source,
            collection: &g.annotations.list_coll,
            table: &g.annotations.list_table,
            layout: &g.annotations.list_layout,
            widths: &g.annotations.list_widths,
            sort: Some(SortShown {
                column: ColumnId::new(g.annotations.sort_field.column_id()),
                dir: g.annotations.sort_dir,
            }),
            look: g.look(),
        },
        |g: &mut Gallery| &mut g.annotations.list_table,
    )
    .cells_version(|g: &Gallery, _| g.annotations.version)
    .on_sort(|g: &mut Gallery, intent, tx| {
        g.annotations.heard_sort(&intent.column, intent.dir, tx);
    })
}

/// Builds the base `Collection` for `list_table`, wiring `icon_slot().corner_badge()` and `dimmed`.
pub fn list_collection(g: &Gallery) -> Collection<Gallery> {
    let look = g.look();
    let icon_points = strata_kit::slots::list::icon_size(look);
    let step = Step::for_tile(look, icon_points, 1.0);
    let slot = icon_slot(|g: &Gallery| &g.annotations.thumbs, step, icon_points).corner_badge(
        |g: &Gallery, _| g.annotations.version,
        |g: &Gallery, rcx: &RowCx<'_>| {
            let item = item_by_id(rcx.entry.id)?;
            resolve_chip(rcx.look, item.state, g.annotations.chip_style).map(CornerBadge::Chip)
        },
    );

    Collection::new(
        LIST_SCOPE,
        |g: &Gallery| (&g.annotations.list_source, &g.annotations.list_coll),
        |g: &mut Gallery| (&g.annotations.list_source, &mut g.annotations.list_coll),
        |g: &Gallery| g.look(),
        |g: &Gallery| g.annotations.version,
    )
    .icon(slot)
    .marks(|_: &Gallery, id: EntryId| row_marks_for(id))
}

/// Renders the live `ListTable`.
pub fn build_list_table(g: &Gallery, layer: &mut Vec<El>) -> El {
    list_table().build(g, list_collection(g).name("strata"), layer)
}

/// Builds the `IconsGrid` with `corner_badge(...)` and `RowMarks.dimmed`.
pub fn icons_grid() -> IconsGrid<Gallery> {
    IconsGrid::new(
        ICONS_SCOPE,
        |_: &Gallery| {
            Collection::new(
                ICONS_SCOPE,
                |g: &Gallery| (&g.annotations.list_source, &g.annotations.icons_coll),
                |g: &mut Gallery| (&g.annotations.list_source, &mut g.annotations.icons_coll),
                |g: &Gallery| g.look(),
                |g: &Gallery| g.annotations.version,
            )
            .marks(|_: &Gallery, id: EntryId| row_marks_for(id))
        },
        |g: &Gallery| IconsParts {
            source: &g.annotations.list_source,
            collection: &g.annotations.icons_coll,
            grid: &g.annotations.icons_grid,
            size: 72.0,
            listing: g.annotations.version,
            look: g.look(),
            thumbs: Some((&g.annotations.thumbs, g.annotations.viewer)),
        },
        |g: &mut Gallery| &mut g.annotations.icons_grid,
    )
    .corner_badge(
        |g: &Gallery, _| g.annotations.version,
        |g: &Gallery, rcx: &RowCx<'_>| {
            let item = item_by_id(rcx.entry.id)?;
            resolve_chip(rcx.look, item.state, g.annotations.chip_style).map(CornerBadge::Chip)
        },
    )
    .details(
        |g: &Gallery, _| g.annotations.version,
        |_: &Gallery, rcx: &RowCx<'_>| {
            let item = item_by_id(rcx.entry.id)?;
            let label = spec_of(item.state)
                .map(|s| s.column_label)
                .filter(|s| !s.is_empty())
                .unwrap_or(item.size_label);
            Some(Arc::from(label))
        },
    )
}

/// Renders the live `IconsGrid`.
pub fn build_icons_grid(g: &Gallery, cx: &mut Cx<Gallery>) -> El {
    icons_grid().scale(cx.env().scale).build(g)
}

/// Builds the 2-column `ColumnsView` with `name_color`, `subtle_badge`, and `RowMarks.dimmed`.
pub fn columns_view() -> ColumnsView<Gallery> {
    ColumnsView::new(
        |g: &Gallery| ColumnsParts {
            sources: &g.annotations.columns_sources,
            state: &g.annotations.columns_state,
            look: g.look(),
        },
        |g: &mut Gallery| ColumnsPartsMut {
            sources: &g.annotations.columns_sources,
            state: &mut g.annotations.columns_state,
            look: &g.look,
        },
    )
    .close_buttons(|_| false)
    .marks(|_: &Gallery, _depth, id: EntryId| row_marks_for(id))
    .name_color(
        |g: &Gallery, _depth, _rcx| g.annotations.version,
        |_: &Gallery, _depth, rcx: &RowCx<'_>| {
            let item = item_by_id(rcx.entry.id)?;
            resolve_name_color(rcx.look, item.state)
        },
    )
    .subtle_badge(
        |g: &Gallery, _depth, _rcx| g.annotations.version,
        |g: &Gallery, _depth, rcx: &RowCx<'_>| {
            let item = item_by_id(rcx.entry.id)?;
            resolve_subtle_badge(rcx.look, item.state, g.annotations.chip_style)
        },
    )
}

/// Renders the live `ColumnsView`.
pub fn build_columns_view(g: &Gallery, cx: &mut Cx<Gallery>) -> El {
    columns_view().build(g, cx)
}

fn row_marks_for(id: EntryId) -> RowMarks {
    let mut marks = RowMarks::default();
    marks.dimmed = item_by_id(id)
        .and_then(|item| spec_of(item.state))
        .is_some_and(|spec| spec.dimmed);
    marks
}

fn git_status_cell(_g: &Gallery, rcx: &RowCx<'_>) -> Cell {
    let Some(spec) = item_by_id(rcx.entry.id).and_then(|item| spec_of(item.state)) else {
        return Cell::text("");
    };
    if spec.column_label.is_empty() {
        return Cell::text("");
    }
    let cell = Cell::text(spec.column_label);
    if spec.dimmed {
        cell.muted()
    } else {
        cell.semantic_color(tone_fg(rcx.look, spec.tone))
    }
}

fn size_cell(_g: &Gallery, rcx: &RowCx<'_>) -> Cell {
    let label = item_by_id(rcx.entry.id).map_or("", |item| item.size_label);
    Cell::text(label).muted()
}
