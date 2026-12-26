// SPDX-License-Identifier: MIT

//! The Icons grid over the pane's listing and collection.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use rune::El;
use strata_components::{
    collection::element::RowCx,
    icons_grid::{IconsGrid, IconsParts},
    thumbnails::CornerBadge,
};
use strata_core::util::DateFormat;

use super::{Icons, VIEW, size};
use crate::{App, details, listing::Row, shell, single, slots::Frame};

pub(crate) fn grid() -> IconsGrid<App> {
    IconsGrid::new(
        VIEW,
        |app: &App| crate::peek::rows(single::collection::<Icons>(app)),
        |app: &App| IconsParts {
            source: app.icons.single.pane.source(),
            collection: app.icons.single.pane.collection(),
            grid: &app.icons.grid,
            size: app.icons.size,
            listing: app.icons.single.pane.thumb_version(),
            look: &app.look,
            thumbs: app.icons.thumbs.id().map(|id| (shell::thumbnails(app), id)),
        },
        |app: &mut App| &mut app.icons.grid,
    )
    .thumbs_mut(|app: &mut App| {
        let id = app.icons.thumbs.id()?;
        let source = app.icons.single.pane.source();
        Some((app.window.thumbnails_mut(), id, source))
    })
    .details(details_version, details_text)
    .tooltip(tooltip_version, tooltip_text)
    .corner_badge(corner_badge_version, corner_badge)
    .on_visible(|app: &mut App, range| {
        // Recorded only: the part asks for the fills once a poll.
        app.icons.fills.see(range);
        false
    })
    .on_wheel(single::wheeled::<Icons>)
    .on_size(size::resized)
}

fn row<'a>(app: &'a App, rcx: &RowCx<'_>) -> Option<&'a Row> {
    app.icons.single.pane.listing()?.row_at(rcx.index)
}

fn details_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    row(app, rcx).map(Row::facts).hash(&mut hasher);
    hasher.finish()
}

fn details_text(app: &App, rcx: &RowCx<'_>) -> Option<Arc<str>> {
    let row = row(app, rcx)?;
    details::icons_line(row.is_folder(), &row.facts()).map(Arc::from)
}

fn tooltip_version_for(app: &App, row: Option<&Row>) -> u64 {
    let mut hasher = DefaultHasher::new();
    row.and_then(|row| row.facts().modified).hash(&mut hasher);
    app.icons.date_format.as_str().hash(&mut hasher);
    if app.icons.date_format == DateFormat::Relative {
        app.icons.dates.epoch().hash(&mut hasher);
    }
    hasher.finish()
}

fn tooltip_text_for(row: Option<&Row>, rcx: &RowCx<'_>, truncated: bool) -> Option<String> {
    details::entry_tooltip(
        rcx.entry.shown_name(),
        row.map(Row::facts).as_ref(),
        true,
        || truncated,
    )
}

fn tooltip_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    tooltip_version_for(app, row(app, rcx))
}

fn tooltip_text(app: &App, rcx: &RowCx<'_>, truncated: bool) -> Option<String> {
    tooltip_text_for(row(app, rcx), rcx, truncated)
}

fn corner_badge_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    crate::file_providers::badge_version(app, rcx.entry.id).hash(&mut hasher);
    app.icons
        .single
        .pane
        .listing()
        .map_or(0, |listing| app.plugins.annotation_rev(listing.location()))
        .hash(&mut hasher);
    hasher.finish()
}

fn corner_badge(app: &App, rcx: &RowCx<'_>) -> Option<CornerBadge> {
    let item = app
        .icons
        .single
        .pane
        .listing()
        .and_then(|listing| crate::plugins::annotations::ui::item_at(app, listing, rcx.index));
    let provider = crate::file_providers::badge_pixels(app, rcx.entry.id);
    crate::plugins::annotations::ui::resolve_corner_badge(&app.look, item, provider)
}

fn hit_row<'a>(app: &'a App, rcx: &RowCx<'_>) -> Option<&'a Row> {
    app.filter.pane.hits()?.row_at(rcx.index)
}

fn results_tooltip_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    tooltip_version_for(app, hit_row(app, rcx))
}

fn results_tooltip_text(app: &App, rcx: &RowCx<'_>, truncated: bool) -> Option<String> {
    tooltip_text_for(hit_row(app, rcx), rcx, truncated)
}

pub(crate) fn results() -> IconsGrid<App> {
    IconsGrid::new(
        VIEW,
        |app: &App| crate::peek::rows(single::results::<Icons>(app)),
        |app: &App| IconsParts {
            source: app.filter.pane.source(),
            collection: app.filter.pane.collection(),
            grid: &app.filter.pane.grid,
            size: app.icons.size,
            listing: app.filter.pane.thumb_version(),
            look: &app.look,
            thumbs: app.icons.thumbs.id().map(|id| (shell::thumbnails(app), id)),
        },
        |app: &mut App| &mut app.filter.pane.grid,
    )
    .thumbs_mut(|app: &mut App| {
        let id = app.icons.thumbs.id()?;
        let source = app.filter.pane.source();
        Some((app.window.thumbnails_mut(), id, source))
    })
    .details(
        |app: &App, rcx: &RowCx<'_>| {
            let mut hasher = DefaultHasher::new();
            crate::filter::pane::path_of(app, rcx.entry.id).hash(&mut hasher);
            hasher.finish()
        },
        |app: &App, rcx: &RowCx<'_>| crate::filter::pane::path_of(app, rcx.entry.id).map(Arc::from),
    )
    .tooltip(results_tooltip_version, results_tooltip_text)
    .badge(
        crate::file_providers::badge_version,
        crate::file_providers::badge_pixels,
    )
    .on_size(size::resized)
}

/// The view: the pane's group around the grid, or around a filter's results.
pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let scale = frame.cx.env().scale;
    app.icons.single.set_scale(scale);
    let wheel_zoom = !app.browser.is_chooser_mode();
    let body = match app.filter.pane.shows() {
        true => results().scale(scale).wheel_zoom(wheel_zoom).build(app),
        false => grid().scale(scale).wheel_zoom(wheel_zoom).build(app),
    };
    Some(single::group::<Icons>(app, body, None))
}
