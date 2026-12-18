// SPDX-License-Identifier: MIT

//! The Columns view over the adapter's listings and state, with Strata's words.

use std::borrow::Cow;

use rune::{El, col};
use strata_components::{
    collection::{
        element::{Collection, RowMarks},
        pointer::{PointerSelection, PointerSettings},
    },
    columns::{ColumnsLabels, ColumnsParts, ColumnsPartsMut, ColumnsView},
    contract::EntryId,
    skeleton::ColumnsSkeleton,
};
use strata_core::i18n::tr;

use super::intents;
use crate::{App, commands, filter, pane_header, rename, shell, surface, tenxer::highlight};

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
            Some(
                ColumnsSkeleton::new(&key)
                    .label(label)
                    .show_sizes(show_sizes)
                    .build(&app.look),
            )
        }
        surface::Status::Empty(said) => Some(surface::drawn(app, &app.columns.surface, said, None)),
        surface::Status::Failed(said) => Some(surface::drawn(
            app,
            &app.columns.surface,
            &said,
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
    .trailing_edge(|app: &App| !crate::preview::draws_divider(app))
    .active_header(|app: &App| !crate::preview::owns_focus(app))
    .escape_closes(|app: &App| {
        !shell::preferences(app).tenxer_mode && !app.browser.is_chooser_mode()
    })
    .close_buttons(|app: &App| !shell::preferences(app).tenxer_mode)
    .collection(column_collection)
    .pointer_for(|app: &App, depth: usize| {
        let chooser = app.browser.is_chooser_mode();
        let modes =
            crate::clicks::for_chooser(crate::clicks::columns(shell::preferences(app)), chooser);
        let selection = if crate::tenxer::focus_pointer_at(app, depth) {
            PointerSelection::Focus
        } else {
            PointerSelection::Select
        };
        PointerSettings::default()
            .modes(modes)
            .selection(selection)
            .rename(!chooser)
            .drags(!chooser)
            .multiple(app.chooser.allows_multiple())
    })
    .header_actions(|app: &App, cx| pane_header::actions::column(app, &cx))
    // The filter field and any listing notices, stacked under the column's header.
    .header_band(|app: &App, cx| header_band(app, cx.depth))
    .marks(row_marks)
    .extra_description(crate::file_providers::badge_version, |app: &App, id| {
        crate::file_providers::badge_description(app, id).map(str::to_owned)
    })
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
    let mut bands = Vec::new();
    bands.extend(filter);
    bands.extend(partial);
    bands.extend(notices);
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
    crate::motion::with_marks(app, id, marks)
}

fn column_collection(app: &App, depth: usize, collection: Collection<App>) -> Collection<App> {
    let collection = collection
        .announce(|_: &App, a| crate::footer::selection_announcement(a))
        .empty(move |app: &App| shown_status(app, depth))
        .icon(app.columns.thumbs.icon(&app.look, depth))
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
            rename::editor(app).slot(),
        ),
        None => collection,
    };
    commands::in_view(collection)
}
