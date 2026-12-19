// SPDX-License-Identifier: MIT
//! Process-wide error/disconnected state for remote network mounts.
//!
//! Tracks remote roots whose mount dropped unexpectedly or failed to connect so
//! pinned sidebar entries and matching entries in `network:///` can wear a
//! corner danger chip, and clears them automatically on reconnect or explicit
//! user disconnect.

use std::{
    cell::RefCell,
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

use rune::Tx;
use strata_components::{collection::element::RowMarks, contract::EntryId};
use strata_core::model::Location;
use strata_fs::{
    adapters::remote_mounts,
    services::{LoadHandle, RemoteMountEvent, is_network_share, remote_mount_root},
};

use crate::{App, shell, sidebar};

/// How long after an intentional sidebar Disconnect completes that trailing
/// `mount-removed` / `ColumnDisconnected` notifications are suppressed.
const INTENTIONAL_DISCONNECT_WINDOW: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    errored: HashSet<Location>,
    in_flight_disconnects: Vec<Location>,
    recent_intentional: Vec<(Location, Instant)>,
    _watch: Option<LoadHandle>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn normalized_root(location: &Location) -> Option<Location> {
    if !is_network_share(location) {
        return None;
    }
    remote_mount_root(location).or_else(|| Some(location.clone()))
}

fn roots_overlap(a: &Location, b: &Location) -> bool {
    a.is_within(b) || b.is_within(a)
}

fn prune_recent_intentional(state: &mut State, now: Instant) {
    state
        .recent_intentional
        .retain(|(_, since)| now.saturating_duration_since(*since) < INTENTIONAL_DISCONNECT_WINDOW);
}

fn is_intentional_disconnect(state: &mut State, root: &Location) -> bool {
    prune_recent_intentional(state, Instant::now());
    state
        .in_flight_disconnects
        .iter()
        .any(|planned| roots_overlap(root, planned))
        || state
            .recent_intentional
            .iter()
            .any(|(planned, _)| roots_overlap(root, planned))
}

/// Starts listening to process-wide GVfs remote mount events if not already listening.
pub(crate) fn ensure_watching() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state._watch.is_some() {
            return;
        }
        state._watch = Some(remote_mounts::follow(Rc::new(handle_mount_event)));
    });
}

fn handle_mount_event(event: RemoteMountEvent) {
    match event {
        RemoteMountEvent::Removed(root) => {
            let intentional =
                STATE.with(|cell| is_intentional_disconnect(&mut cell.borrow_mut(), &root));
            if intentional {
                clear_error(&root);
            } else {
                mark_error(&root);
            }
        }
        RemoteMountEvent::Added(root) => {
            STATE.with(|cell| {
                cell.borrow_mut()
                    .recent_intentional
                    .retain(|(planned, _)| !roots_overlap(&root, planned));
            });
            clear_error(&root);
        }
    }
}

/// Records that the remote mount enclosing `location` dropped or failed to connect.
pub(crate) fn mark_error(location: &Location) {
    let Some(root) = normalized_root(location) else {
        return;
    };
    let changed = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if is_intentional_disconnect(&mut state, &root) {
            return false;
        }
        state.errored.insert(root)
    });
    if changed {
        notify_windows();
    }
}

/// Clears any recorded error state for the remote mount enclosing `location`.
pub(crate) fn clear_error(location: &Location) {
    let Some(root) = normalized_root(location) else {
        return;
    };
    let changed = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let before = state.errored.len();
        state
            .errored
            .retain(|errored| !roots_overlap(&root, errored));
        state.errored.len() != before
    });
    if changed {
        notify_windows();
    }
}

/// Notes that the user explicitly initiated Disconnect on `root` from the sidebar.
pub(crate) fn begin_intentional_disconnect(root: &Location) {
    let Some(normalized) = normalized_root(root) else {
        return;
    };
    STATE.with(|cell| {
        cell.borrow_mut().in_flight_disconnects.push(normalized);
    });
    clear_error(root);
}

/// Completes an intentional Disconnect guard, keeping a short grace window after unmount succeeds.
pub(crate) fn finish_intentional_disconnect(root: &Location, failed_still_mounted: bool) {
    let Some(normalized) = normalized_root(root) else {
        return;
    };
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if let Some(index) = state
            .in_flight_disconnects
            .iter()
            .position(|planned| roots_overlap(&normalized, planned))
        {
            state.in_flight_disconnects.remove(index);
        }
        let now = Instant::now();
        prune_recent_intentional(&mut state, now);
        if !failed_still_mounted {
            state.recent_intentional.push((normalized, now));
        }
    });
}

/// Clears any recent intentional-disconnect grace entry when the user explicitly retries mounting.
pub(crate) fn clear_intentional_disconnect(location: &Location) {
    let Some(normalized) = normalized_root(location) else {
        return;
    };
    STATE.with(|cell| {
        cell.borrow_mut()
            .recent_intentional
            .retain(|(planned, _)| !roots_overlap(&normalized, planned));
    });
}

/// Whether `location` belongs to a remote mount currently in an errored/disconnected state.
pub(crate) fn is_errored(location: &Location) -> bool {
    if !is_network_share(location) {
        return false;
    }
    STATE.with(|cell| {
        cell.borrow()
            .errored
            .iter()
            .any(|root| location.is_within(root))
    })
}

/// Whether `location` is disconnected in `app`'s browser or in the process-wide remote error table.
pub(crate) fn is_location_disconnected(app: &App, location: &Location) -> bool {
    if is_errored(location) {
        return true;
    }
    (0..)
        .map_while(|depth| app.browser.location_at(depth).map(|loc| (depth, loc)))
        .any(|(depth, open)| app.browser.column_disconnected(depth) && location.is_within(&open))
}

/// Whether any entry in `entries` belongs to a disconnected folder or errored remote mount.
pub(crate) fn any_entry_disconnected(app: &App, entries: &[strata_core::model::FileEntry]) -> bool {
    entries
        .iter()
        .any(|entry| is_location_disconnected(app, &entry.location))
}

/// Applies disconnected-column dimming and Network-screen error-chip marks to `marks`.
pub(crate) fn with_marks(app: &App, depth: usize, id: EntryId, mut marks: RowMarks) -> RowMarks {
    if app.browser.column_disconnected(depth) {
        marks.disconnected = true;
    }
    if is_network_entry_errored(app, depth, id) {
        marks.error_chip = true;
    }
    marks
}

fn is_network_entry_errored(app: &App, depth: usize, id: EntryId) -> bool {
    let in_network = app
        .browser
        .location_at(depth)
        .is_some_and(|location| location.uri_value() == Some("network:///"));
    if !in_network {
        return false;
    }
    if let Some(entry) = crate::filter::targets::at(app, depth, id) {
        return is_errored(&entry.location);
    }
    let Some(view) = shell::shown_view(app) else {
        return false;
    };
    let Some(position) = (view.rows.position)(app, (depth, id)) else {
        return false;
    };
    app.browser
        .with_column_entries(depth, |entries| {
            entries
                .get(position)
                .is_some_and(|entry| is_errored(&entry.location))
        })
        .unwrap_or(false)
}

fn notify_windows() {
    shell::for_each_window(|later| {
        later.then(|app: &mut App, _: &mut Tx| {
            sidebar::relist_if_started(app);
            true
        });
    });
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.errored.clear();
        state.in_flight_disconnects.clear();
        state.recent_intentional.clear();
    });
}

#[cfg(test)]
mod tests;
