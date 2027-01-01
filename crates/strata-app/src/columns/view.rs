// SPDX-License-Identifier: MIT

//! The Columns view over the adapter's listings and state, with Strata's words.

use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash, Hasher},
};

use rune::{Color, El, col};
use strata_components::{
    collection::{
        element::{Collection, RowCx, RowMarks},
        pointer::PointerSettings,
    },
    columns::{ColumnsLabels, ColumnsParts, ColumnsPartsMut, ColumnsView, ROW_GAP_Y, SubtleBadge},
    contract::EntryId,
    skeleton::ColumnsSkeleton,
};
use strata_core::i18n::tr;

use super::{intents, size};
use crate::{
    App, commands, filter, network_page, pane_header, rename, shell, surface, tenxer::highlight,
};

/// The view's words, translated once: the language changes only on restart.
pub(super) struct Labels(ColumnsLabels);

impl Labels {
    pub(super) fn translated() -> Self {
        let mut labels = ColumnsLabels::default();
        labels.strip = tr("Columns");
        labels.close = tr("Close this pane");
        labels.loading = tr("Loading");
        labels.width = tr("Column width");
        labels.pane = tr("Columns view");
        labels.list = tr("Files");
        labels.reveal = rust_i18n::t!("Reveal %{value1} column", value1 = "{name}").into_owned();
        labels.truncated =
            tr("This directory has more entries than could be loaded; showing a partial listing.");
        Self(labels)
    }
}

fn surface_status(app: &App, depth: usize) -> Option<surface::Status<'_>> {
    let listing = app.columns.listings.columns.get(depth)?;
    if strata_components::contract::EntrySource::is_empty(listing)
        && !listing.is_loading()
        && surface::failed(listing, depth).is_none()
        && crate::motion::defers_empty_state(app, Some(depth))
    {
        return None;
    }
    app.columns.surface.status(depth, listing)
}

fn status_description(app: &App, depth: usize) -> Option<Cow<'_, str>> {
    if app.columns.listings.hits_at(depth) || filter::shows_in_place(app, depth) {
        if let Some(said) = filter::status(app) {
            return Some(Cow::Owned(said));
        }
        if app.columns.listings.hits_at(depth) {
            return None;
        }
    }
    surface_status(app, depth).map(|status| status.description())
}

fn shown_status(app: &App, depth: usize) -> Option<El> {
    if app.columns.listings.hits_at(depth) || filter::shows_in_place(app, depth) {
        if let Some(el) = filter::status_element(app) {
            return Some(el);
        }
        if app.columns.listings.hits_at(depth) {
            return None;
        }
    }
    match surface_status(app, depth)? {
        surface::Status::Pending => None,
        surface::Status::Loading(label) => {
            let key = format!("columns-{depth}-skeleton");
            let show_sizes = shell::preferences(app).columns_show_sizes;
            let (look, chosen) = (&app.look, size::chosen(app));
            Some(
                ColumnsSkeleton::new(&key)
                    .label(label)
                    .show_sizes(show_sizes)
                    .row_height(size::row_height(look, chosen) + 2.0 * ROW_GAP_Y)
                    .icon_size(size::icon_points(look, chosen))
                    .build(look),
            )
        }
        status => Some(surface::drawn(
            app,
            &app.columns.surface,
            &status,
            Some(depth),
        )),
    }
}

pub(crate) fn view(app: &App) -> ColumnsView<App> {
    ColumnsView::new(
        |app: &App| ColumnsParts {
            sources: &app.columns.listings,
            state: &app.columns.state,
            look: &app.look,
        },
        |app: &mut App| ColumnsPartsMut {
            sources: &app.columns.listings,
            state: &mut app.columns.state,
            look: &app.look,
        },
    )
    .labels(app.columns.labels.0.clone())
    .dnd(crate::dnd::binder(app))
    .content_types(crate::dnd::CONTENT_TYPES)
    .drop_action(intents::drop_action)
    // "Show sizes in Columns view", read at each build: the popover's row changes it live.
    .show_sizes(|app: &App| shell::preferences(app).columns_show_sizes)
    .row_icon_size(|app: &App, look| size::icon_points(look, size::chosen(app)))
    .row_height(|app: &App, look| size::row_height(look, size::chosen(app)))
    .trailing_edge(|app: &App| !crate::preview::draws_divider(app))
    .active_header(|app: &App| !crate::preview::owns_focus(app))
    .escape_closes(|app: &App| {
        !shell::preferences(app).tenxer_mode && !app.browser.is_chooser_mode()
    })
    .close_buttons(|app: &App| !shell::preferences(app).tenxer_mode)
    .collection(column_collection)
    .pointer_settings(|app: &App| {
        let chooser = app.browser.is_chooser_mode();
        let modes =
            crate::clicks::for_chooser(crate::clicks::columns(shell::preferences(app)), chooser);
        PointerSettings::default()
            .modes(modes)
            .rename(!chooser)
            .drags(!chooser)
            .multiple(app.chooser.allows_multiple())
    })
    .header_actions(|app: &App, cx| pane_header::actions::column(app, &cx))
    // The filter field and any listing notices, stacked under the column's header.
    .header_band(|app: &App, cx| header_band(app, cx.depth))
    .marks(row_marks)
    .extra_description(extra_description_version, extra_description_text)
    .name_color(annotation_row_version, row_name_color)
    .subtle_badge(annotation_row_version, row_subtle_badge)
    .on_intent(intents::heard)
}

fn header_band(app: &App, depth: usize) -> Option<El> {
    let filter = filter::column_band(app, depth);
    let partial = filter::partial_notice(app, depth);
    let scope = format!("columns-{depth}");
    let notices = app.columns.listings.columns.get(depth).and_then(|listing| {
        surface::notices(
            &app.look,
            &app.columns.surface,
            surface::NoticeSlot {
                scope: &scope,
                listing,
                administrator: depth == 0,
            },
        )
    });
    let network = app
        .columns
        .listings
        .columns
        .get(depth)
        .and_then(|listing| network_page::panel(app, listing.location(), depth));
    let mut bands = Vec::new();
    bands.extend(filter);
    bands.extend(partial);
    bands.extend(notices);
    bands.extend(network);
    match bands.len() {
        0 => None,
        1 => bands.pop(),
        _ => Some(col().w_full().min_w(0.0).children(bands)),
    }
}

pub(crate) fn row_marks(app: &App, depth: usize, id: EntryId) -> RowMarks {
    let marks = filter::marks(app, depth, id);
    let marks = if app.columns.shows_hits(depth) {
        highlight::hit_marks(app, id, marks)
    } else if let Some(column) = app.columns.listing(depth)
        && (highlight::has_find(app) || column.has_filter())
    {
        highlight::listing_marks(app, column.displayed_name_of(id), column.filter(), marks)
    } else {
        marks
    };
    let marks = crate::dnd::with_marks(app, id, crate::clipboard::with_marks(app, id, marks));
    let marks = crate::remote_status::with_marks(app, depth, id, marks);
    let marks = crate::shelf::with_marks(app, id, marks);
    let mut marks = crate::motion::with_marks(app, id, marks);
    if let Some(column) = app.columns.annotatable_shown(depth)
        && let Some(item) = crate::plugins::annotations::ui::item_for_id(app, column, id)
    {
        marks.dimmed = item.dimmed;
    }
    marks
}

fn annotation_row_version(app: &App, depth: usize, _rcx: &RowCx<'_>) -> u64 {
    app.columns
        .annotatable_shown(depth)
        .map_or(0, |column| app.plugins.annotation_rev(column.location()))
}

fn row_name_color(app: &App, depth: usize, rcx: &RowCx<'_>) -> Option<Color> {
    let column = app.columns.annotatable_shown(depth)?;
    let item = crate::plugins::annotations::ui::item_at(app, column, rcx.index)?;
    crate::plugins::annotations::ui::resolve_tone_or_color(
        rcx.look,
        item.name_color.as_deref(),
        item.name_tone,
    )
}

fn row_subtle_badge(app: &App, depth: usize, rcx: &RowCx<'_>) -> Option<SubtleBadge> {
    let column = app.columns.annotatable_shown(depth)?;
    let item = crate::plugins::annotations::ui::item_at(app, column, rcx.index)?;
    crate::plugins::annotations::ui::resolve_subtle_badge(rcx.look, item)
}

fn extra_description_version(app: &App, id: EntryId) -> u64 {
    let mut hasher = DefaultHasher::new();
    crate::file_providers::badge_version(app, id).hash(&mut hasher);
    if let Some((loc, _)) = app.columns.listings.location_and_row_for_id(id) {
        app.plugins.annotation_rev(loc).hash(&mut hasher);
    }
    crate::remote_status::revision().hash(&mut hasher);
    hasher.finish()
}

fn extra_description_text(app: &App, id: EntryId) -> Option<String> {
    let remote = crate::remote_status::network_entry_description_by_id(app, id);
    let provider = crate::file_providers::badge_description(app, id);
    let ann_a11y = app
        .columns
        .listings
        .location_and_row_for_id(id)
        .and_then(|(loc, row)| {
            app.plugins
                .annotation_for(loc)?
                .items
                .get(row.native_name().as_ref())?
                .a11y_label
                .as_deref()
        });
    crate::plugins::annotations::ui::combine_a11y(remote, provider, ann_a11y)
}

fn column_collection(app: &App, depth: usize, collection: Collection<App>) -> Collection<App> {
    let collection = collection
        .announce(|_: &App, a| crate::footer::selection_announcement(a))
        .empty(move |app: &App| shown_status(app, depth))
        .icon(app.columns.thumbs.icon(&app.look, size::chosen(app), depth))
        .on_drag_phase(|app: &mut App, d, key, tx| crate::dnd::drag_phase(app, d, key, tx))
        .on_visible(move |app: &mut App, range| {
            // Recorded only: the part syncs the store and asks for fills once a poll.
            app.columns.thumbs.see(depth, range.clone());
            app.columns.fills.see(depth, range);
            false
        });
    let collection = match status_description(app, depth) {
        Some(said) => collection.description(said.into_owned()),
        None => collection,
    };
    let keys = super::live_keys(shell::preferences(app), app.chooser.allows_multiple());
    let collection = match keys {
        Some(keys) => collection.settings(keys),
        None => collection,
    };
    // The editor answers in the column its edit names, and in no other.
    let collection = match app.columns.scope(depth) {
        Some(scope) => collection.rename(
            move |app: &App| app.rename.state.renaming_in(&scope),
            rename::editor(app)
                .max_height(|look| look.row.columns)
                .slot(),
        ),
        None => collection,
    };
    commands::in_view(collection)
}
