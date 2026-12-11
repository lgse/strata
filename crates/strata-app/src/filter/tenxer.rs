// SPDX-License-Identifier: MIT

use std::ops::Range;

use rune::Tx;
use strata_components::{
    collection::{
        keyboard::{Command as NavCommand, Target as NavTarget},
        selection::{AnchorRule, Position},
    },
    contract::{Direction, EntryId, EntrySource},
    filter_bar::filter::{Polled, Shows},
    footer::{FilterCounts, FilterMark},
};
use strata_core::model::Location;
use strata_desktop::keys::{
    KeyPress,
    bindings::{DOWN, LEFT, RIGHT, UP},
};
use strata_fs::services::{PathMatcher, PathQuery};

use super::{
    OpenIn, flush_search, has_pending_search, place::Where, prepare_open, result_entry, results,
    route, shows_in_place, targets,
};
use crate::{
    App,
    commands::{Call, Outcome},
    listing::Column,
    shell,
};

/// The in-place footer counts last computed, and the column snapshot they counted.
#[derive(Default)]
pub(super) struct InPlaceCache {
    entry: Option<Counted>,
    /// How many times the rows were recounted rather than served from the cache.
    #[cfg(test)]
    pub(super) recomputed: usize,
}

struct Counted {
    /// The filter session that opened the column.
    serial: u64,
    depth: usize,
    /// [`Column::version`] of the counted rows.
    version: u64,
    query: String,
    counts: FilterCounts,
}

impl InPlaceCache {
    fn hit(&self, serial: u64, depth: usize, version: u64, query: &str) -> Option<FilterCounts> {
        self.entry
            .as_ref()
            .filter(|c| {
                c.serial == serial && c.depth == depth && c.version == version && c.query == query
            })
            .map(|c| c.counts)
    }
}

fn open_shown(app: &App, open: &OpenIn) -> bool {
    Where::shown(app) == Some(open.place)
        && match open.place {
            Where::Columns => crate::tenxer::focused_listing_depth(app) == Some(open.depth),
            _ => open.place.depth_shown(app, open.depth),
        }
}

pub(crate) fn mark(app: &App) -> Option<FilterMark> {
    let open = app.filter.open_in.as_ref()?;
    if !app.filter.state.is_open() {
        return None;
    }
    let query = app.filter.state.text();
    if query.trim().is_empty() || !open_shown(app, open) {
        return None;
    }
    if app.filter.forced_recursive {
        Some(FilterMark::Search(query.to_owned()))
    } else if shell::preferences(app).tenxer_mode {
        Some(FilterMark::Filter(query.to_owned()))
    } else {
        None
    }
}

pub(crate) fn footer_counts(app: &App) -> Option<FilterCounts> {
    let open = app.filter.open_in.as_ref()?;
    if !app.filter.state.is_open()
        || app.filter.state.text().trim().is_empty()
        || !open_shown(app, open)
    {
        return None;
    }
    if shows_in_place(app, open.depth)
        && let Some(column) = open.place.listing(app, open.depth)
    {
        let version = column.version();
        let query = app.filter.state.text();
        let serial = app.filter.serial;
        if let Some(counts) = app
            .filter
            .in_place_counts
            .borrow()
            .hit(serial, open.depth, version, query)
        {
            return Some(counts);
        }
        let total = column.len();
        let folders = (0..total)
            .filter(|&index| {
                column
                    .row_at(index)
                    .is_some_and(crate::listing::Row::is_folder)
            })
            .count();
        let counts = FilterCounts {
            files: total - folders,
            folders,
            displayed: true,
        };
        let mut cache = app.filter.in_place_counts.borrow_mut();
        cache.entry = Some(Counted {
            serial,
            depth: open.depth,
            version,
            query: query.to_owned(),
            counts,
        });
        #[cfg(test)]
        {
            cache.recomputed += 1;
        }
        return Some(counts);
    }
    let items = &app.filter.items;
    let folders = items.iter().filter(|item| item.is_directory).count();
    let files = items.len() - folders;
    let pending = app.filter.debounce.borrow().is_some() || app.filter.session.awaiting();
    let displayed = open.place.shows_hits(app, open.depth) && !(items.is_empty() && pending);
    Some(FilterCounts {
        files,
        folders,
        displayed,
    })
}

/// The subfolder search hit under the cursor, as a path below the searched folder.
pub(crate) fn current_hit_path(app: &App) -> Option<String> {
    if !app.filter.forced_recursive {
        return None;
    }
    let open = app.filter.open_in.as_ref()?;
    if !open_shown(app, open) {
        return None;
    }
    let (_, entry) = targets::under_cursor(app)?;
    super::hits::relative_display_path(&open.folder, &entry.location)
}

fn non_empty_open(app: &App) -> bool {
    app.filter.state.is_open() && !app.filter.state.text().trim().is_empty()
}

/// Whether a subfolder search (`s`) is open in the shown column.
pub(crate) fn search_active(app: &App) -> bool {
    app.filter.forced_recursive && non_empty_open(app)
}

/// Dismisses an open subfolder search (`s`), restoring any `f` filter it borrowed.
pub(crate) fn dismiss_search_only(app: &mut App, tx: &mut Tx) -> bool {
    let borrowed = app.filter.saved_filter.take();
    if !app.filter.forced_recursive && borrowed.is_none() {
        return false;
    }
    app.filter.forced_recursive = false;
    let saved = borrowed.unwrap_or_default();
    if saved.trim().is_empty() {
        let polled = app.filter.state.close();
        route(app, polled, tx);
    } else {
        apply_tenxer_query(app, &saved, Apply::COMMIT_FILTER, tx);
        focus_results_or_view(app, tx);
    }
    true
}

/// Clears an open listing filter (`f`).
pub(crate) fn dismiss_filter_only(app: &mut App, tx: &mut Tx) -> bool {
    if app.filter.forced_recursive || !non_empty_open(app) {
        return false;
    }
    let polled = app.filter.state.close();
    route(app, polled, tx);
    true
}

fn opening_in_tenxer(app: &App) -> Option<OpenIn> {
    let place = Where::shown(app)?;
    let depth = match place {
        Where::Columns => crate::tenxer::focused_listing_depth(app)?,
        pane => pane.pane(app)?.depth()?,
    };
    let folder = app.browser.location_at(depth)?;
    Some(OpenIn {
        place,
        depth,
        folder,
    })
}

/// Whether the filter is open on `target`.
fn open_on(app: &App, target: &OpenIn) -> bool {
    app.filter.open_in.as_ref() == Some(target) && app.filter.state.is_open()
}

/// `BrowserView::listing_filter`: the current or saved `f` query in the focused listing.
pub(crate) fn listing_filter_query(app: &App) -> Option<String> {
    let target = opening_in_tenxer(app)?;
    if !open_on(app, &target) {
        return None;
    }
    let text = if app.filter.forced_recursive {
        app.filter.saved_filter.clone().unwrap_or_default()
    } else {
        app.filter.state.text().to_owned()
    };
    (!text.trim().is_empty()).then_some(text)
}

#[derive(Clone, Copy)]
struct Apply {
    forced: bool,
    flush: bool,
}

impl Apply {
    const FILTER: Self = Self {
        forced: false,
        flush: false,
    };
    const COMMIT_FILTER: Self = Self {
        forced: false,
        flush: true,
    };
    const SEARCH: Self = Self {
        forced: true,
        flush: false,
    };
    const COMMIT_SEARCH: Self = Self {
        forced: true,
        flush: true,
    };
}

fn apply_tenxer_query(app: &mut App, query: &str, how: Apply, tx: &mut Tx) {
    let Some(opening) = opening_in_tenxer(app) else {
        return;
    };
    if query.trim().is_empty() && !how.forced {
        if open_on(app, &opening) {
            let polled = app.filter.state.close();
            route(app, polled, tx);
        }
        return;
    }
    let before = opening.place.listing_position(app, opening.depth);
    prepare_open(app, opening, tx);
    app.filter.forced_recursive = how.forced;
    app.filter.tenxer_owned = true;
    let polled = edit_query(app, query, before);
    app.filter.state.edit.focused = false;
    app.filter.typed = app.filter.state.text().to_owned();
    route(app, polled, tx);
    if how.flush && !query.trim().is_empty() {
        flush_search(app, query, tx);
    }
}

fn edit_query(app: &mut App, query: &str, before: Position) -> Polled {
    let state = &mut app.filter.state;
    if !state.is_open() {
        return state.open_with(query, before);
    }
    state.edit.replace_text(query.to_owned());
    state.edit.set_caret(query.len());
    state.text_edited(before)
}

/// `BrowserView::set_listing_filter`: updates the focused listing's `f` filter live.
pub(crate) fn set_listing_filter(app: &mut App, query: &str, tx: &mut Tx) {
    app.filter.saved_filter = None;
    apply_tenxer_query(app, query, Apply::FILTER, tx);
}

/// `BrowserView::commit_listing_filter`: flushes `query` and returns focus to the results/view.
pub(crate) fn commit_listing_filter(app: &mut App, query: &str, tx: &mut Tx) {
    app.filter.saved_filter = None;
    apply_tenxer_query(app, query, Apply::COMMIT_FILTER, tx);
    focus_results_or_view(app, tx);
}

/// `BrowserView::clear_listing_filter`: clears an active `f` filter and focuses the listing.
pub(crate) fn clear_listing_filter(app: &mut App, tx: &mut Tx) -> bool {
    let Some(target) = opening_in_tenxer(app) else {
        return false;
    };
    if !open_on(app, &target) || app.filter.state.text().is_empty() {
        return false;
    }
    let polled = app.filter.state.close();
    route(app, polled, tx);
    focus_results_or_view(app, tx);
    true
}

/// `BrowserView::begin_listing_search`: starts `s` on a local folder, saving any active `f` query.
pub(crate) fn begin_listing_search(app: &mut App) -> Option<String> {
    let target = opening_in_tenxer(app)?;
    target.folder.native_path()?;
    if app.filter.open_in.as_ref() == Some(&target) && search_active(app) {
        return Some(app.filter.state.text().to_owned());
    }
    let saved = listing_filter_query(app).unwrap_or_default();
    app.filter.saved_filter = Some(saved);
    Some(String::new())
}

/// `BrowserView::set_listing_search`: updates `s` hits live, or previews the saved `f` filter when empty.
pub(crate) fn set_listing_search(app: &mut App, query: &str, tx: &mut Tx) {
    if query.trim().is_empty() {
        let saved = app.filter.saved_filter.clone().unwrap_or_default();
        apply_tenxer_query(app, &saved, Apply::FILTER, tx);
        return;
    }
    let _ = crate::tenxer::end_all_ranges(app);
    apply_tenxer_query(app, query, Apply::SEARCH, tx);
}

/// `BrowserView::commit_listing_search`: commits `query`, or dismisses `s` when empty.
pub(crate) fn commit_listing_search(app: &mut App, query: &str, tx: &mut Tx) {
    if query.trim().is_empty() {
        if !dismiss_search_only(app, tx) {
            focus_results_or_view(app, tx);
        }
        return;
    }
    apply_tenxer_query(app, query, Apply::COMMIT_SEARCH, tx);
    focus_results_or_view(app, tx);
}

pub(crate) fn end_tenxer_filters(app: &mut App, tx: &mut Tx) {
    app.filter.saved_filter = None;
    app.filter.focus_on_arrival = false;
    if app.filter.tenxer_owned || app.filter.forced_recursive {
        let polled = app.filter.state.close();
        route(app, polled, tx);
    }
}

/// Whether filter or search results show in place of the listing (replaced or narrowed in place).
pub(crate) fn results_shown(app: &App) -> bool {
    app.filter.open_in.as_ref().is_some_and(|open| {
        open.place.shows_hits(app, open.depth) || shows_in_place(app, open.depth)
    })
}

/// Focuses visible filter/search results in the shown view, returning `false` when none show.
pub(crate) fn focus_visible_results(app: &App, tx: &mut Tx) -> bool {
    let Some(open) = app.filter.open_in.as_ref() else {
        return false;
    };
    if !open.place.shows_hits(app, open.depth) && !shows_in_place(app, open.depth) {
        return false;
    }
    tx.focus_when_shown(open.place.view_key(), true);
    true
}

fn cursor_on_first_result(app: &mut App, tx: &mut Tx) -> bool {
    let Some(open) = app.filter.open_in.clone() else {
        return false;
    };
    let shows_hits = open.place.shows_hits(app, open.depth);
    let active = shows_hits || shows_in_place(app, open.depth);
    let without_cursor = active
        && open
            .place
            .shown_with_selection(app, open.depth)
            .is_some_and(|(source, selection)| {
                !source.is_empty() && selection.cursor_index(source).is_none()
            });
    if !without_cursor {
        return false;
    }
    if open.place == Where::Columns {
        app.columns.move_cursor_to(open.depth, 0, tx);
        if !shows_hits {
            shell::publish(app);
        }
        return true;
    }
    if !shows_hits {
        if let Some(pane) = open.place.pane_mut(app) {
            pane.move_cursor_to(open.depth, 0, tx);
        }
        shell::publish(app);
        return true;
    }
    {
        let (source, collection) = app.filter.pane.parts_mut();
        let _ = collection
            .selection
            .move_cursor(source, 0, AnchorRule::Keep);
        collection.note_selection(source);
        collection.keyboard_moved();
    }
    app.filter.pane.reveal_index(open.place.view_key(), 0, tx);
    true
}

fn mark_results_keyboard(app: &mut App) {
    let Some(open) = app.filter.open_in.clone() else {
        return;
    };
    let shows_hits = open.place.shows_hits(app, open.depth);
    if !shows_hits && !shows_in_place(app, open.depth) {
        return;
    }
    let has_cursor = open
        .place
        .shown_with_selection(app, open.depth)
        .is_some_and(|(source, selection)| selection.cursor_index(source).is_some());
    if !has_cursor {
        return;
    }
    if open.place == Where::Columns {
        app.columns.keyboard_moved(open.depth);
    } else if shows_hits {
        app.filter.pane.parts_mut().1.keyboard_moved();
    } else if let Some(pane) = open.place.pane_mut(app) {
        pane.keyboard_moved();
    }
}

pub(super) fn results_arrived(app: &mut App, tx: &mut Tx) {
    if !app.filter.focus_on_arrival {
        return;
    }
    let waiting = app
        .filter
        .open_in
        .as_ref()
        .is_some_and(|open| tx.focused().is_none_or(|key| key == open.place.view_key()));
    if !waiting || cursor_on_first_result(app, tx) {
        app.filter.focus_on_arrival = false;
    }
}

fn focus_results_or_view(app: &mut App, tx: &mut Tx) {
    app.filter.focus_on_arrival = app.filter.open_in.is_some();
    let _ = cursor_on_first_result(app, tx);
    mark_results_keyboard(app);
    if !focus_visible_results(app, tx)
        && let Some(view) = shell::view_focus(app)
    {
        tx.focus_when_shown(view, true);
    }
}

pub(crate) fn settled_descent_folder(app: &App, at_cursor: bool) -> Option<Option<Location>> {
    let Some(open) = app.filter.open_in.as_ref() else {
        return Some(None);
    };
    if at_cursor {
        if let Some((_, entry)) = targets::under_cursor(app) {
            return Some(entry.is_directory().then_some(entry.location));
        }
        if shows_in_place(app, open.depth)
            && let Some((source, selection)) = open.place.shown_with_selection(app, open.depth)
            && let Some(index) = selection.cursor_index(source)
            && let Some(entry) = result_entry(app, source.id_at(index))
        {
            return Some(entry.is_directory().then_some(entry.location));
        }
    }
    if open
        .place
        .listing(app, open.depth)
        .is_some_and(Column::is_loading)
    {
        return None;
    }
    let in_place = app.filter.state.shows() == Shows::InPlace;
    if !in_place && has_pending_search(app) {
        return None;
    }
    let shown = results(app).source;
    let folder = (!shown.is_empty())
        .then(|| shown.id_at(0))
        .and_then(|id| result_entry(app, id))
        .filter(|entry| entry.is_directory())
        .map(|entry| entry.location);
    Some(folder)
}

pub(crate) fn reveal_search_hit(app: &mut App, tx: &mut Tx) -> bool {
    if !search_active(app) {
        return false;
    }
    let Some((_, entry)) = targets::under_cursor(app) else {
        return false;
    };
    let Some(folder) = entry.location.parent() else {
        return false;
    };
    app.filter.saved_filter = None;
    let polled = app.filter.state.close();
    route(app, polled, tx);
    shell::publish(app);
    app.browser.reveal_locations(folder, vec![entry.location]);
    if let Some(view) = shell::shown_view(app)
        && (view.shows)("columns")
    {
        app.columns
            .follow_active(app.browser.active_depth(), &app.look, tx);
    }
    true
}

pub(super) fn fallback_vim_arrow(press: &KeyPress) -> Option<Direction> {
    if !press.used_fallback() {
        return None;
    }
    if press.is(DOWN.alternates()) {
        Some(Direction::Down)
    } else if press.is(UP.alternates()) {
        Some(Direction::Up)
    } else if press.is(LEFT.alternates()) {
        Some(Direction::Left)
    } else if press.is(RIGHT.alternates()) {
        Some(Direction::Right)
    } else {
        None
    }
}

pub(super) fn result_vim_arrow(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let Some(dir) = call.press.and_then(fallback_vim_arrow) else {
        return Outcome::Declined;
    };
    let prefs = shell::preferences(app);
    if !prefs.tenxer_mode && prefs.type_to_search {
        return Outcome::Declined;
    }
    let target = NavTarget::Step(dir);
    let command = if prefs.tenxer_mode {
        NavCommand::Cursor(target)
    } else {
        NavCommand::Select(target)
    };
    if crate::tenxer::run_collection_command(app, command, tx) {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

thread_local! {
    static HIT_MATCHER: std::cell::RefCell<Option<(String, PathMatcher)>> =
        const { std::cell::RefCell::new(None) };
}

/// The name result `id` shows, while it is one of the results shown.
pub(crate) fn hit_name(app: &App, id: EntryId) -> Option<&str> {
    let entry = app.filter.found.get(&id)?;
    Some(entry.display_name.as_str())
}

pub(crate) fn hit_name_ranges(app: &App, id: EntryId) -> Option<Vec<Range<usize>>> {
    let open = app.filter.open_in.as_ref()?;
    let fuzzy = app.filter.forced_recursive || shell::preferences(app).tenxer_mode;
    if !fuzzy || !app.filter.state.is_open() {
        return None;
    }
    let entry = app.filter.found.get(&id)?;
    let (root, path) = (open.folder.native_path()?, entry.location.native_path()?);
    let query = app.filter.state.text().trim();
    Some(HIT_MATCHER.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|(last, _)| last != query) {
            *cached = Some((query.to_owned(), PathMatcher::new(&PathQuery::parse(query))));
        }
        let (_, matcher) = cached.as_mut().expect("cached above");
        matcher.name_highlight(root, path)
    }))
}
