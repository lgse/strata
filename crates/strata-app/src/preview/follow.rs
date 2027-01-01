// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::model::FileEntry;
use strata_fs::app::{Browser, BrowserEvent, EntrySplice};

use super::{preview_target, session, window};
use crate::{App, filter, shell, slots::Heard};

pub(super) fn hear(event: &BrowserEvent, browser: &Browser, heard: &mut Heard<'_, App>) {
    match event {
        BrowserEvent::PreviewRequested { entry, automatic } => {
            hear_request(entry.clone(), *automatic, browser, heard);
        }
        BrowserEvent::FocusChanged {
            depth,
            position: Some(position),
            ..
        }
        | BrowserEvent::SelectionSetChanged {
            depth,
            focused: position,
            ..
        } => {
            let depth = *depth;
            let entry = browser.entry_at(depth, *position);
            heard.then(move |app: &mut App, tx: &mut Tx| follow_focus(app, depth, entry, tx));
        }
        BrowserEvent::SelectionSynced {
            depth,
            focused: Some(position),
        } => {
            let depth = *depth;
            let entry = browser.entry_at(depth, *position);
            heard
                .then(move |app: &mut App, tx: &mut Tx| follow_synced_focus(app, depth, entry, tx));
        }
        BrowserEvent::FocusChanged {
            depth,
            position: None,
            ..
        } => {
            let depth = *depth;
            heard.then(move |app: &mut App, tx: &mut Tx| follow_focus(app, depth, None, tx));
        }
        BrowserEvent::SelectionSynced {
            depth,
            focused: None,
        } => {
            let depth = *depth;
            heard.then(move |app: &mut App, tx: &mut Tx| follow_synced_focus(app, depth, None, tx));
        }
        BrowserEvent::LoadFinished { depth, .. } | BrowserEvent::LoadFailed { depth, .. } => {
            let depth = *depth;
            heard.then(move |app: &mut App, _: &mut Tx| {
                session::click_opened(app, depth);
                false
            });
        }
        BrowserEvent::EntriesSpliced { depth, splices } => hear_splices(*depth, splices, heard),
        _ => {}
    }
}

fn hear_request(entry: FileEntry, automatic: bool, browser: &Browser, heard: &mut Heard<'_, App>) {
    let active_depth = browser.active_depth();
    heard.then(move |app: &mut App, tx: &mut Tx| {
        if window::uses_window(app) {
            if automatic {
                return false;
            }
            if crate::remote_status::out_of_reach(app, active_depth, std::slice::from_ref(&entry)) {
                crate::open_failed::report_disconnected(app);
                return true;
            }
            let target = window::classify_entry(Some(entry), active_depth);
            window::open_or_update(app, target, false, tx);
            return true;
        }
        if automatic && holds_automatic(app) {
            return false;
        }
        if crate::remote_status::out_of_reach(app, active_depth, std::slice::from_ref(&entry)) {
            if automatic {
                return false;
            }
            crate::open_failed::report_disconnected(app);
            return true;
        }
        session::show(app, entry, active_depth, tx);
        true
    });
}

fn holds_automatic(app: &App) -> bool {
    app.preview.dismissed || crate::menus::targets_entry(app)
}

fn hear_splices(depth: usize, splices: &[EntrySplice], heard: &mut Heard<'_, App>) {
    if !splices.iter().any(|s: &EntrySplice| s.removed > 0) {
        return;
    }
    heard.then(move |app: &mut App, tx: &mut Tx| follow_removal(app, depth, tx));
}

fn follow_synced_focus(app: &mut App, depth: usize, entry: Option<FileEntry>, tx: &mut Tx) -> bool {
    if window::uses_window(app) {
        if !follows_window_selection(app) {
            return false;
        }
        window::follow_selection(app, window::window_selection(app), true);
        return false;
    }
    // Releasing a marquee updates cursor/anchor for Shift+arrow, but must not open a closed preview.
    if session::ended_band(app, depth) && !app.preview.drawer.is_open() {
        return false;
    }
    follow_focus(app, depth, entry, tx)
}

pub(super) fn follow_focus(
    app: &mut App,
    depth: usize,
    entry: Option<FileEntry>,
    tx: &mut Tx,
) -> bool {
    if window::uses_window(app) {
        if !follows_window_selection(app) {
            return false;
        }
        window::follow_selection(app, window::window_selection(app), true);
        return false;
    }
    if !follows_selection(app) {
        return false;
    }
    if app.browser.column_disconnected(depth) {
        session::clear_target(app, tx);
        return true;
    }
    if let Some(target) = preview_target(entry.clone()) {
        session::show_after_focus_change(app, target, Some(depth), tx);
    } else {
        session::lend_slot_to_child(app, depth, entry.as_ref());
        session::clear_target(app, tx);
    }
    true
}

/// A plain click on the entry a context menu already selected changes no selection, so the preview
/// follows it here.
pub(crate) fn follow_reclick(app: &mut App, depth: usize, entry: Option<FileEntry>, tx: &mut Tx) {
    let Some(entry) = entry else {
        return;
    };
    if window::uses_window(app) {
        if follows_window_selection(app) {
            window::follow_selection(app, window::window_selection(app), false);
        }
        return;
    }
    let shown = app
        .preview
        .current
        .as_ref()
        .is_some_and(|current| current.location == entry.location);
    if !shown {
        follow_focus(app, depth, Some(entry), tx);
    }
}

/// A plain press on blank listing space clears the selection but leaves the cursor on the
/// previewed file, so it dismisses that preview here.
pub(crate) fn dismiss_for_blank_press(app: &mut App, tx: &mut Tx) {
    if window::uses_window(app) {
        if window::is_open_for(shell::window_id(app)) {
            window::follow_selection(app, window::WindowSelection::Cleared, false);
        }
        return;
    }
    if app.preview.enabled && app.preview.current.is_some() {
        session::close(app, tx);
    }
}

pub(super) fn follows_window_selection(app: &App) -> bool {
    window::is_open_for(shell::window_id(app))
        && !session::in_band(app)
        && !crate::menus::targets_entry(app)
}

fn follows_selection(app: &App) -> bool {
    // The selection a context menu's secondary press made picks its target, not the preview's file.
    app.preview.enabled && !session::in_band(app) && !crate::menus::targets_entry(app)
}

fn follow_removal(app: &mut App, depth: usize, tx: &mut Tx) -> bool {
    if window::uses_window(app) {
        if follows_window_selection(app) {
            window::follow_selection(app, window::window_selection(app), false);
        }
        return false;
    }
    if !app.preview.enabled || app.preview.current_depth != Some(depth) {
        return false;
    }
    let Some(current) = app.preview.current.clone() else {
        return false;
    };
    let still_present = app
        .browser
        .with_column_entries(depth, |entries| {
            entries
                .iter()
                .any(|entry| entry.location == current.location)
        })
        .unwrap_or_default();
    if !still_present {
        session::clear_target(app, tx);
        return true;
    }
    false
}

/// Updates an already-open preview when the user moves the cursor or selection among filtered results.
pub(crate) fn follow_filter_pick(app: &mut App) {
    if window::uses_window(app) {
        if !window::is_open_for(shell::window_id(app)) {
            return;
        }
        let later = app.preview.loader.later.clone();
        later.then(|app: &mut App, _: &mut Tx| {
            if follows_window_selection(app) {
                window::follow_selection(app, window::window_selection(app), true);
            }
            false
        });
        return;
    }
    if !app.preview.enabled {
        return;
    }
    let later = app.preview.loader.later.clone();
    later.then(
        |app: &mut App, tx: &mut Tx| match filter::targets::focused_or_selected(app) {
            Some((depth, entry)) => follow_synced_focus(app, depth, Some(entry), tx),
            None => false,
        },
    );
}

pub(crate) fn follow_active_column(app: &mut App, tx: &mut Tx) {
    if window::uses_window(app) {
        if follows_window_selection(app) {
            window::follow_selection(app, window::window_selection(app), false);
        }
        return;
    }
    let Some(depth) = app.browser.active_depth() else {
        return;
    };
    let entry = app.browser.cursor_entry(depth);
    follow_focus(app, depth, entry, tx);
}

pub(crate) fn note_click_opening(app: &mut App, depth: usize, position: usize) {
    app.preview.click_opening = app
        .browser
        .entry_at(depth, position)
        .filter(FileEntry::is_directory)
        .map(|entry| entry.location)
        .filter(|folder| !app.browser.is_open_child(depth, folder))
        .map(|folder| super::ClickOpening { depth, folder });
}

/// Unlike `note_click_opening`, also arms a re-entry of the open child, so the slot it
/// borrows holds still while the pointer is down.
pub(crate) fn note_press_opening(app: &mut App, depth: usize, position: usize) {
    app.preview.click_opening = app
        .browser
        .entry_at(depth, position)
        .filter(FileEntry::is_directory)
        .map(|entry| super::ClickOpening {
            depth,
            folder: entry.location,
        });
}

/// Ends a press that no navigation took over (a drag, a cancel, or a re-entered open
/// child), so its marker does not linger into the next gesture.
pub(crate) fn clear_press_opening(app: &mut App) {
    app.preview.click_opening = None;
}

pub(crate) fn follow_filter_close(app: &mut App) {
    if window::uses_window(app) {
        if !window::is_open_for(shell::window_id(app)) {
            return;
        }
        let later = app.preview.loader.later.clone();
        later.then(|app: &mut App, _: &mut Tx| {
            if follows_window_selection(app) {
                window::follow_selection(app, window::window_selection(app), false);
            }
            false
        });
        return;
    }
    if !app.preview.enabled {
        return;
    }
    let later = app.preview.loader.later.clone();
    later.then(|app: &mut App, tx: &mut Tx| {
        let (depth, entry) = session::selected_entry(app);
        follow_focus(app, depth.unwrap_or(0), entry, tx)
    });
}
