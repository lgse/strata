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

/// How long an intentional sidebar Disconnect suppresses error-chip marking for
/// the resulting `mount-removed` signal.
const INTENTIONAL_DISCONNECT_WINDOW: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    errored: HashSet<Location>,
    disconnecting: Vec<(Location, Instant)>,
    version: u64,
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

fn prune_disconnecting(state: &mut State, now: Instant) {
    state
        .disconnecting
        .retain(|(_, since)| now.saturating_duration_since(*since) < INTENTIONAL_DISCONNECT_WINDOW);
}

fn was_intentional_disconnect(state: &mut State, root: &Location) -> bool {
    prune_disconnecting(state, Instant::now());
    let before = state.disconnecting.len();
    state
        .disconnecting
        .retain(|(planned, _)| !root.is_within(planned) && !planned.is_within(root));
    state.disconnecting.len() != before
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
                STATE.with(|cell| was_intentional_disconnect(&mut cell.borrow_mut(), &root));
            if intentional {
                clear_error(&root);
            } else {
                mark_error(&root);
            }
        }
        RemoteMountEvent::Added(root) => {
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
        if state.errored.insert(root) {
            state.version += 1;
            true
        } else {
            false
        }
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
            .retain(|errored| !root.is_within(errored) && !errored.is_within(&root));
        if state.errored.len() != before {
            state.version += 1;
            true
        } else {
            false
        }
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
        let mut state = cell.borrow_mut();
        prune_disconnecting(&mut state, Instant::now());
        state.disconnecting.push((normalized, Instant::now()));
    });
    clear_error(root);
}

/// Cleans up an intentional Disconnect guard when the unmount failed and the share stayed mounted.
pub(crate) fn finish_intentional_disconnect(root: &Location, failed_still_mounted: bool) {
    if !failed_still_mounted {
        return;
    }
    let Some(normalized) = normalized_root(root) else {
        return;
    };
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.disconnecting.retain(|(planned, _)| {
            !normalized.is_within(planned) && !planned.is_within(&normalized)
        });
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
    shell::notify_all_windows(|app: &mut App, _: &mut Tx| {
        sidebar::relist_if_started(app);
        true
    });
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.errored.clear();
        state.disconnecting.clear();
        state.version = 0;
    });
}

#[cfg(test)]
mod tests;
