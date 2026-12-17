// SPDX-License-Identifier: MIT

use strata_components::{
    collection::selection::Selection,
    contract::{EntryId, EntrySource},
};
use strata_core::model::FileEntry;

use crate::App;

/// The column showing replacement search results, while one does.
pub(crate) fn showing_depth(app: &App) -> Option<usize> {
    let open = app.filter.open_in.as_ref()?;
    open.place.shows_hits(app, open.depth).then_some(open.depth)
}

/// Whether replacement search results currently show in the open filter's column.
pub(crate) fn showing_results(app: &App) -> bool {
    showing_depth(app).is_some()
}

/// What the results' column shows, and their selection.
fn shown(app: &App, depth: usize) -> Option<(&dyn EntrySource, &Selection)> {
    let open = app.filter.open_in.as_ref()?;
    open.place.shown_with_selection(app, depth)
}

pub(crate) fn selected(app: &App) -> Option<Vec<FileEntry>> {
    selected_with_depth(app).map(|(selected, _)| selected)
}

pub(crate) fn results_focused(app: &App) -> bool {
    showing_depth(app).is_some_and(|depth| crate::tenxer::focused_listing_depth(app) == Some(depth))
}

/// A visible search in another column must not override the active listing.
pub(crate) fn command_selection(app: &App) -> Option<(Vec<FileEntry>, usize)> {
    if crate::shell::preferences(app).tenxer_mode && !results_focused(app) {
        return None;
    }
    selected_with_depth(app)
}

/// [`selected`], with the column the results show in.
pub(crate) fn selected_with_depth(app: &App) -> Option<(Vec<FileEntry>, usize)> {
    let depth = showing_depth(app)?;
    let (source, selection) = shown(app, depth)?;
    let selected = (0..source.len())
        .filter(|index| selection.is_selected_at(source, *index))
        .filter_map(|index| app.filter.found.get(&source.id_at(index)).cloned())
        .collect();
    Some((selected, depth))
}

pub(crate) fn under_cursor(app: &App) -> Option<(usize, FileEntry)> {
    let depth = showing_depth(app)?;
    let (_, selection) = shown(app, depth)?;
    let entry = app.filter.found.get(&selection.cursor()?)?;
    Some((depth, entry.clone()))
}

pub(crate) fn preview_result(app: &App) -> Option<(usize, FileEntry)> {
    let depth = showing_depth(app)?;
    let (source, selection) = shown(app, depth)?;
    let id = selection
        .cursor()
        .filter(|id| selection.contains(source, *id))
        .or_else(|| {
            (0..source.len())
                .find(|index| selection.is_selected_at(source, *index))
                .map(|index| source.id_at(index))
        })?;
    let entry = app.filter.found.get(&id)?.clone();
    Some((depth, entry))
}

/// The selected result, or the result under the keyboard cursor when selection is empty.
pub(crate) fn focused_or_selected(app: &App) -> Option<(usize, FileEntry)> {
    preview_result(app).or_else(|| under_cursor(app))
}

/// Whether column `depth` currently displays replacement search results.
pub(crate) fn showing_at(app: &App, depth: usize) -> bool {
    showing_depth(app) == Some(depth)
}

/// The selected or focused result in column `depth`, when results replace its listing.
pub(crate) fn cursor_at(app: &App, depth: usize) -> Option<FileEntry> {
    if !showing_at(app, depth) {
        return None;
    }
    focused_or_selected(app).map(|(_, entry)| entry)
}

/// Filtered entries currently displayed in column `depth`, when a filter or search
/// narrows or replaces that column's listing.
pub(crate) fn displayed_at(app: &App, depth: usize) -> Option<Vec<FileEntry>> {
    let open = app.filter.open_in.as_ref()?;
    if open.depth != depth {
        return None;
    }
    if open.place.shows_hits(app, depth) {
        let (source, _) = open.place.shown_with_selection(app, depth)?;
        let entries = (0..source.len())
            .filter_map(|index| app.filter.found.get(&source.id_at(index)).cloned())
            .collect();
        return Some(entries);
    }
    if super::shows_in_place(app, depth) {
        let column = open.place.listing(app, depth)?;
        let entries = (0..column.len())
            .filter_map(|index| {
                let position = column.position_of(column.id_at(index))?;
                app.browser.entry_at(depth, position)
            })
            .collect();
        return Some(entries);
    }
    None
}

/// Result `id`'s entry, when column `depth` shows results.
pub(crate) fn at(app: &App, depth: usize, id: EntryId) -> Option<FileEntry> {
    (showing_depth(app)? == depth)
        .then(|| app.filter.found.get(&id).cloned())
        .flatten()
}

pub(crate) fn of_row(app: &App, depth: usize, id: EntryId) -> Option<Vec<FileEntry>> {
    let entry = at(app, depth, id)?;
    let selected = selected(app).unwrap_or_default();
    let within = selected
        .iter()
        .any(|other| other.location == entry.location);
    Some(if within { selected } else { vec![entry] })
}
