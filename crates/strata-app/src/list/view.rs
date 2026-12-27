// SPDX-License-Identifier: MIT

//! The List table over the pane's listing and collection.

use std::hash::{DefaultHasher, Hash, Hasher};

use rune::{El, col, text};
use strata_components::{
    collection::element::{Collection, LABEL, Roles, RowCx, Slot, dim_hidden},
    list_table::{ListParts, ListTable, ROW_GAP_Y},
    scroll::WheelHandoff,
};
use strata_kit::look::Look;

use super::{List, VIEW, columns, size};
use crate::{App, details, single, slots::Frame};

fn row_icon_points(app: &App, look: &Look) -> f32 {
    size::icon_points(look, app.list.size.chosen)
}

pub(super) fn table(app: &App) -> ListTable<App> {
    ListTable::new(
        VIEW,
        columns::columns_for(app),
        |app: &App| ListParts {
            source: app.list.single.pane.source(),
            collection: app.list.single.pane.collection(),
            table: &app.list.table,
            layout: &app.list.layout,
            widths: &app.list.widths,
            sort: crate::sort::headings::shown(app),
            look: &app.look,
        },
        |app: &mut App| &mut app.list.table,
    )
    .labels(app.list.menu_labels.clone())
    .row_icon_size(row_icon_points)
    .row_height(|app: &App, look: &Look| size::row_height(look, app.list.size.chosen))
    .cells_version(columns::cells_version)
    .tooltip(columns::row_tooltip)
    .follow_sideways(crate::peek::follow_sideways)
    .on_viewport(crate::peek::constrain_list_viewport)
    .on_layout(|app: &mut App, change, _| columns::keep_layout(app, change))
    .on_widths(|app: &mut App, widths, _| columns::keep_widths(app, widths))
    .on_sort(|app: &mut App, intent, tx| crate::sort::headings::pressed(app, intent, tx))
}

/// The pane's collection, with the rows the viewport shows recorded for the fills.
fn base(app: &App) -> Collection<App> {
    crate::peek::rows(single::collection::<List>(app))
        .icon(app.list.thumbs.icon(&app.look, app.list.size.chosen))
        .on_visible(|app: &mut App, range| {
            // Recorded only: the part asks for the fills and syncs the thumbnails once a poll.
            app.list.fills.see(range.clone());
            app.list.thumbs.see(range);
            false
        })
}

/// The collection with the table's parts: what the poll ticks.
pub(crate) fn ticked(app: &App) -> Collection<App> {
    table(app).collection(app, base(app))
}

pub(crate) fn results(app: &App) -> Collection<App> {
    let paths = app.filter.pane.recursive;
    let feed = app.filter.pane.list_feed().clone();
    crate::peek::rows(single::results::<List>(app))
        .roles(Roles::LIST)
        .icon(app.list.thumbs.icon(&app.look, app.list.size.chosen))
        .on_visible(|app: &mut App, range| {
            app.list.thumbs.see(range);
            false
        })
        .icon_points(row_icon_points)
        .row_height(move |app: &App, look: &Look| {
            size::result_height(look, app.list.size.chosen, paths)
        })
        .row_gap_y(ROW_GAP_Y)
        .on_scroll(move |pos| feed.set(pos))
        .label(Slot::new(results_label_version, results_label))
}

fn results_label_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    let modified = app
        .filter
        .pane
        .hits()
        .and_then(|hits| hits.row_at(rcx.index))
        .and_then(|row| row.facts().modified);
    modified.hash(&mut hasher);
    app.list.date_format.as_str().hash(&mut hasher);
    if app.list.relative_dates {
        app.list.dates.epoch().hash(&mut hasher);
    }
    hasher.finish()
}

/// A result's name, and its path under it while there is one.
fn results_label(app: &App, rcx: &RowCx<'_>) -> El {
    let kit = &rcx.look.kit;
    let line = |words: String, key: &'static str, font, color| {
        text(words)
            .key(key)
            .a11y_hidden()
            .font(font)
            .color(color)
            .truncate_middle()
            .shrink()
            .min_w(0.0)
    };
    let shown_name = rcx.entry.shown_name();
    let spans = rcx.state.marks.name_matches.spans(rcx.look);
    let mut name = line(
        shown_name.to_owned(),
        LABEL,
        kit.ty.ui_compact,
        kit.c.text_base,
    )
    .spans(spans);
    let can_tip = rcx.hover_live
        && !rcx.state.renaming
        && !rcx.state.marks.dragging
        && !rcx.state.marks.peek_anchor
        && !shown_name.is_empty();
    let date_tip = can_tip
        .then(|| {
            let row = app.filter.pane.hits()?.row_at(rcx.index)?;
            let date = details::modified_tooltip_date(&row.facts())?;
            details::entry_tooltip_text(shown_name, false, Some(&date))
        })
        .flatten();
    if can_tip && date_tip.is_none() {
        name = name
            .help_when_truncated(strata_components::tooltip::wrappable(shown_name).into_owned())
            .help_delay(strata_components::tooltip::ENTRY_DELAY_SECS);
    }
    let mut label = col().shrink().min_w(0.0).child(name);
    if let Some(path) = crate::filter::pane::path_of(app, rcx.entry.id) {
        let path = line(path, LABEL, kit.ty.small, kit.c.text_muted);
        label = label.child(col().key("path").min_w(0.0).child(path));
    }
    if let Some(tip) = date_tip {
        label = label
            .help(tip)
            .help_delay(strata_components::tooltip::ENTRY_DELAY_SECS);
    }
    dim_hidden(label, rcx)
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let scale = frame.cx.env().scale;
    app.list.single.set_scale(scale);
    app.list.thumbs.set_scale(scale);
    let handoff = wheel_handoff(app, frame.cx);
    let columns = columns_button(app, handoff.clone(), frame.layer);
    let body = match app.filter.pane.shows() {
        true => results(app).build(app),
        false => table(app)
            .wheel_handoff(handoff)
            .build(app, base(app), frame.layer),
    };
    Some(single::group::<List>(app, body, Some(columns)))
}

fn wheel_handoff(app: &App, cx: &rune::Cx<App>) -> WheelHandoff {
    let listing = crate::shell::view_focus(app).and_then(|key| cx.window_layout(key));
    let viewports = crate::shell::listing_viewports(app)
        .into_iter()
        .filter_map(|path| Some((path.clone(), cx.window_layout(&path)?)))
        .collect();
    WheelHandoff::new(listing, viewports)
}

fn columns_button(app: &App, handoff: WheelHandoff, layer: &mut Vec<El>) -> El {
    table(app).wheel_handoff(handoff).columns_button(app, layer)
}
