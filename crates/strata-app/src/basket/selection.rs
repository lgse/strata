// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::Tx;
use strata_components::collection::keyboard::Command;
use strata_core::model::{FileEntry, Location};
use strata_fs::{app::Browser, services::RequestId};

use super::{Basket, clear};
use crate::{App, commands::On, filter, shell, slots::TabKey, tenxer};

#[derive(PartialEq, Eq)]
pub(super) struct Pane {
    tab: TabKey,
    depth: usize,
    request: RequestId,
    filtering: bool,
    in_place_version: Option<(u64, u64)>,
    show_hidden: bool,
    selection_rev: u64,
}

impl Pane {
    fn current(app: &App) -> Option<Self> {
        Self::at(app, tenxer::focused_listing_depth(app)?)
    }

    fn at(app: &App, depth: usize) -> Option<Self> {
        let show_hidden = app
            .browser
            .requested_column_preferences(depth)
            .is_some_and(|prefs| prefs.show_hidden);
        Some(Self {
            tab: shell::tabs::shown_tab(app),
            depth,
            request: app.browser.column_request_id(depth)?,
            filtering: filter::is_active_at(app, depth),
            in_place_version: filter::in_place_version(app, depth),
            show_hidden,
            selection_rev: app.browser.selection_revision(),
        })
    }

    fn same_listing(&self, other: &Self) -> bool {
        self.tab == other.tab
            && self.depth == other.depth
            && self.request == other.request
            && self.filtering == other.filtering
            && self.in_place_version == other.in_place_version
            && self.show_hidden == other.show_hidden
    }

    fn entered_filter(&self, other: &Self) -> bool {
        self.tab == other.tab
            && self.depth == other.depth
            && self.request == other.request
            && self.show_hidden == other.show_hidden
            && !self.filtering
            && other.filtering
            && other.in_place_version.is_none()
    }
}

/// Publish pending edits and report whether the basket or its pane highlights changed.
pub(crate) fn sync_pending(app: &mut App) -> bool {
    if !app.basket.is_active() {
        return false;
    }
    shell::publish(app);
    restore(app)
}

/// Reconciles explicit mark edits (Ctrl+click, Shift+click, marquee, Ctrl+A/R, visual range)
/// from `depth` into the window-scoped 10xer basket.
pub(crate) fn on_pane_selection_edit(app: &mut App, depth: Option<usize>) -> bool {
    let Some(depth) = depth else {
        return false;
    };
    if app.basket.in_toggle
        || app.basket.open
        || !tenxer::focus_pointer_at(app, depth)
        || app
            .browser
            .column_snapshot(depth)
            .is_none_or(|column| column.loading)
    {
        return false;
    }
    shell::publish(app);
    let Some(pane) = Pane::at(app, depth) else {
        return false;
    };
    let Some(folder) = app.browser.location_at(depth) else {
        return false;
    };
    let projected = app.basket.is_active()
        && (app
            .basket
            .pane
            .as_ref()
            .is_some_and(|last| last.same_listing(&pane))
            || app.basket.touched_panes.contains(&(pane.tab, folder)));
    if projected {
        return reconcile_pane(app, pane);
    }
    let filled = app.browser.filled_entries(depth);
    if filled.is_empty() {
        return false;
    }
    mark_touched(app, pane.tab, depth);
    let added = app.basket.extend(filled);
    if added.changed {
        super::refresh_capabilities(app);
    }
    if added.evicted {
        sync_all_fills(app);
    } else if app.basket.is_active() {
        sync_fill(app, depth);
    }
    if app.basket.is_active() {
        app.basket.pane = Pane::at(app, depth);
    }
    added.changed
}

/// Keyboard commands can arrive before the poll following a selection edit.
pub(crate) fn operation_targets(app: &mut App, on: &On) -> Option<Vec<FileEntry>> {
    if matches!(on, On::Focus) {
        sync_pending(app);
    }
    targets(app, on)
}

/// A context menu on an unmarked item must never act on files from another folder.
pub(crate) fn targets(app: &App, on: &On) -> Option<Vec<FileEntry>> {
    if !app.basket.is_active() || !shell::preferences(app).tenxer_mode {
        return None;
    }
    let items = &app.basket.items;
    let selected = match on {
        On::Focus => !filter::targets::results_focused(app),
        On::Row((depth, _)) if filter::targets::showing_at(app, *depth) => false,
        On::Row((_, id)) => items
            .iter()
            .any(|item| shell::known_id(app, &item.entry.location) == Some(*id)),
        On::Place(_) | On::Column(_) => false,
    };
    selected.then(|| items.iter().map(|item| item.entry.clone()).collect())
}

impl Basket {
    fn contains(&self, location: &Location) -> bool {
        self.items
            .iter()
            .any(|item| item.entry.location == *location)
    }

    fn has_unstaged(&self, filled: impl IntoIterator<Item = Location>) -> bool {
        let staged: HashSet<_> = self.items.iter().map(|item| &item.entry.location).collect();
        filled.into_iter().any(|loc| !staged.contains(&loc))
    }
}

fn mark_touched(app: &mut App, tab: TabKey, depth: usize) {
    if let Some(folder) = app.browser.location_at(depth) {
        app.basket.touched_panes.insert((tab, folder));
    }
}

pub(super) fn clear_fills(app: &mut App) {
    let shown = shell::tabs::shown_tab(app);
    let touched = std::mem::take(&mut app.basket.touched_panes);
    for (tab, folder) in touched {
        let browser = if tab == shown {
            Some(&app.browser)
        } else {
            shell::tabs::tab_browser(app, tab)
        };
        if let Some(browser) = browser {
            clear_folder_fill(browser, &folder);
        }
    }
}

fn clear_folder_fill(browser: &Browser, folder: &Location) {
    for depth in 0.. {
        let Some(location) = browser.location_at(depth) else {
            break;
        };
        if location == *folder {
            browser.sync_pane_fill(depth, &[]);
        }
    }
}

pub(super) fn sync_all_fills(app: &App) {
    let shown = shell::tabs::shown_tab(app);
    for (tab, folder) in &app.basket.touched_panes {
        let browser = if *tab == shown {
            Some(&app.browser)
        } else {
            shell::tabs::tab_browser(app, *tab)
        };
        if let Some(browser) = browser {
            sync_folder_fill(browser, &app.basket, folder);
        }
    }
}

fn sync_folder_fill(browser: &Browser, basket: &Basket, folder: &Location) {
    for depth in 0.. {
        let Some(location) = browser.location_at(depth) else {
            break;
        };
        if location == *folder {
            sync_browser_fill_at(browser, basket, depth);
        }
    }
}

pub(crate) fn clear_selection(app: &mut App) -> bool {
    if !app.basket.is_active() {
        return false;
    }
    clear(app);
    true
}

// Keep the native collection in charge of cursor movement, load cursors and range selection.
pub(crate) fn toggle(app: &mut App, tx: &mut Tx) -> bool {
    if !shell::preferences(app).tenxer_mode
        || app.browser.is_chooser_mode()
        || filter::targets::results_focused(app)
        || tenxer::active_range(app).is_some()
    {
        return false;
    }
    sync_pending(app);
    shell::publish(app);
    let Some(pane) = Pane::current(app) else {
        return false;
    };
    let was_active = app.basket.is_active();
    let target = visible_cursor_entry(app, &pane);
    app.basket.in_toggle = true;
    let toggled = tenxer::run_collection_command(app, Command::ToggleAdvance, tx);
    app.basket.in_toggle = false;
    if !toggled {
        return false;
    }
    if target.is_none() {
        return true;
    }
    shell::publish(app);
    let filled = app.browser.filled_entries(pane.depth);
    if was_active
        && let Some(entry) = target
        && app.basket.contains(&entry.location)
    {
        super::remove_exact(app, &entry.location);
        sync_fill(app, pane.depth);
    } else if !filled.is_empty() {
        mark_touched(app, pane.tab, pane.depth);
        let filled_locations: Vec<Location> = filled.iter().map(|e| e.location.clone()).collect();
        let added = app.basket.extend(filled);
        if added.changed {
            super::refresh_capabilities(app);
        }
        if added.evicted {
            sync_all_fills(app);
        } else if !was_active || app.basket.has_unstaged(filled_locations) {
            sync_fill(app, pane.depth);
        }
    }
    if app.basket.is_active() {
        mark_touched(app, pane.tab, pane.depth);
        app.basket.pane = Pane::current(app);
    }
    true
}

fn visible_cursor_entry(app: &App, pane: &Pane) -> Option<FileEntry> {
    let target = app.browser.cursor_entry(pane.depth)?;
    if !pane.filtering {
        return Some(target);
    }
    let displayed = filter::targets::displayed_at(app, pane.depth).unwrap_or_default();
    displayed
        .iter()
        .any(|entry| entry.location == target.location)
        .then_some(target)
}

// Keep the cross-folder selection projected into newly visited or refiltered listings.
// Explicit mark edits reconcile via `on_pane_selection_edit` rather than incidental cursor moves.
pub(super) fn restore(app: &mut App) -> bool {
    if !app.basket.is_active() || app.basket.open || filter::targets::results_focused(app) {
        return false;
    }
    if crate::menus::targets_entry(app) || app.columns.location_hold.is_some() {
        app.basket.pane = None;
        return false;
    }
    let Some(pane) = Pane::current(app) else {
        return false;
    };
    if app.basket.pane.as_ref() == Some(&pane) {
        return false;
    }
    if app
        .browser
        .column_snapshot(pane.depth)
        .is_none_or(|c| c.loading)
    {
        return false;
    }
    if let Some(last) = &app.basket.pane
        && (last.entered_filter(&pane) || last.same_listing(&pane))
    {
        app.basket.pane = Some(pane);
        return false;
    }
    let changed = sync_fill(app, pane.depth);
    mark_touched(app, pane.tab, pane.depth);
    app.basket.pane = Pane::current(app);
    changed
}

/// Reconciles the current folder's slice of `basket.items` after Ctrl+A, Ctrl+R, visual range,
/// or pointer selection changes so commands never act on visibly unselected rows.
fn reconcile_pane(app: &mut App, pane: Pane) -> bool {
    let Some(folder) = app.browser.location_at(pane.depth) else {
        return false;
    };
    let filled = app.browser.filled_entries(pane.depth);
    let filled_set: HashSet<Location> = filled.iter().map(|e| e.location.clone()).collect();
    let displayed = pane.filtering.then(|| {
        filter::targets::displayed_at(app, pane.depth)
            .unwrap_or_default()
            .into_iter()
            .map(|entry| entry.location)
            .collect::<HashSet<_>>()
    });
    let before = app.basket.items.len();
    let browser = &app.browser;
    app.basket.items.retain(|item| {
        let in_pane = pane_contains(browser, &pane, &folder, displayed.as_ref(), &item.entry);
        !in_pane || filled_set.contains(&item.entry.location)
    });
    let removed = app.basket.items.len() != before;
    let added = app.basket.add_entries(filled);
    let changed = removed || added.changed;
    if app.basket.items.is_empty() {
        mark_touched(app, pane.tab, pane.depth);
        clear_fills(app);
    }
    if changed {
        app.basket.changed();
        super::refresh_capabilities(app);
    }
    if app.basket.is_active() {
        mark_touched(app, pane.tab, pane.depth);
        if added.evicted {
            sync_all_fills(app);
        } else if app.basket.has_unstaged(filled_set) {
            sync_fill(app, pane.depth);
        }
        app.basket.pane = Pane::at(app, pane.depth);
    }
    changed
}

fn is_flattened(folder: &Location) -> bool {
    folder.is_recent_location() || folder.is_camera_photo_root()
}

fn pane_contains(
    browser: &Browser,
    pane: &Pane,
    folder: &Location,
    displayed: Option<&HashSet<Location>>,
    entry: &FileEntry,
) -> bool {
    if !pane.show_hidden && entry.is_hidden {
        return false;
    }
    if let Some(displayed) = displayed {
        return displayed.contains(&entry.location);
    }
    if is_flattened(folder) {
        browser
            .resolve_entry_at(pane.depth, 0, &entry.location)
            .is_some()
    } else {
        entry.location.parent().as_ref() == Some(folder)
    }
}

fn sync_fill(app: &App, depth: usize) -> bool {
    sync_browser_fill_at(&app.browser, &app.basket, depth)
}

fn sync_browser_fill_at(browser: &Browser, basket: &Basket, depth: usize) -> bool {
    let Some(folder) = browser.location_at(depth) else {
        return false;
    };
    let show_hidden = browser
        .requested_column_preferences(depth)
        .is_some_and(|prefs| prefs.show_hidden);
    let flattened = is_flattened(&folder);
    let positions: Vec<_> = basket
        .items
        .iter()
        .filter(|item| flattened || item.entry.location.parent().as_ref() == Some(&folder))
        .filter_map(|item| browser.resolve_entry_at(depth, 0, &item.entry.location))
        .filter(|(_, entry)| show_hidden || !entry.is_hidden)
        .map(|(position, _)| position)
        .collect();
    if positions.is_empty() && browser.filled_entries(depth).is_empty() {
        return false;
    }
    browser.sync_pane_fill(depth, &positions)
}
