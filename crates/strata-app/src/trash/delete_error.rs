// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::location_bar::elide_middle;
use strata_core::{
    i18n::tr,
    model::{EntryKind, FileEntry, Location, MetadataValue, administrator_access_available},
};
use strata_fs::services::{DeleteBlocker, OperationRequestId};

use super::{
    dialog::Kind,
    sizes::{Reach, deletion_reach},
};
use crate::{
    App,
    error_dialog::{self, Error, ErrorAction},
    filter, shell,
    slots::TabKey,
};

/// An operation that finished with errors (`OperationCompletedWithErrors`).
pub(crate) struct Failed {
    pub(crate) message: String,
    pub(crate) retryable: Vec<Location>,
    pub(crate) others_failed: bool,
    pub(crate) blocker: Option<DeleteBlocker>,
}

pub(super) struct DeleteErrorRetry {
    pub(super) entries: Vec<FileEntry>,
    pub(super) require_choice: bool,
}

pub(super) fn completed_with_errors(
    app: &mut App,
    request_id: Option<OperationRequestId>,
    failed: Failed,
) -> bool {
    let entries = request_id
        .and_then(|id| {
            app.trash
                .foreground_trashing
                .take_if(|(pending, _)| *pending == id)
                .map(|(_, entries)| entries)
        })
        .unwrap_or_default();
    let entries = retryable_delete_entries(entries, &failed.retryable);
    show_partial_operation_failure(
        app,
        failed.message,
        failed.blocker,
        DeleteErrorRetry {
            entries,
            require_choice: failed.others_failed,
        },
    )
}

pub(crate) fn background_completed_with_errors(
    app: &mut App,
    tab: TabKey,
    request_id: OperationRequestId,
    failed: Failed,
) -> bool {
    let Some(has_foreground) =
        shell::tabs::tab_browser(app, tab).map(|browser| browser.has_foreground_operation())
    else {
        return false;
    };
    let entries = shell::tabs::with_tab_trash(app, tab, |_, trash| {
        trash.docked_trashing.remove(&request_id)
    })
    .flatten()
    .unwrap_or_default();
    let entries = retryable_delete_entries(entries, &failed.retryable);
    let require_choice = failed.others_failed || has_foreground;
    show_partial_operation_failure_for_tab(
        app,
        PartialFailure {
            origin_tab: tab,
            message: failed.message,
            blocker: failed.blocker,
            retry: DeleteErrorRetry {
                entries,
                require_choice,
            },
        },
    )
}

struct PartialFailure {
    origin_tab: TabKey,
    message: String,
    blocker: Option<DeleteBlocker>,
    retry: DeleteErrorRetry,
}

pub(super) fn show_partial_operation_failure(
    app: &mut App,
    message: String,
    blocker: Option<DeleteBlocker>,
    retry: DeleteErrorRetry,
) -> bool {
    let origin_tab = shell::tabs::shown_tab(app);
    show_partial_operation_failure_for_tab(
        app,
        PartialFailure {
            origin_tab,
            message,
            blocker,
            retry,
        },
    )
}

fn show_partial_operation_failure_for_tab(app: &mut App, failure: PartialFailure) -> bool {
    let PartialFailure {
        origin_tab,
        message,
        blocker,
        retry,
    } = failure;
    if !retry.entries.is_empty() && !retry.require_choice {
        super::show_for_tab(app, origin_tab, retry.entries, Kind::TrashUnavailable);
        return true;
    }
    let admin = blocker
        .as_ref()
        .and_then(|blocker| administrator_retry_target(blocker, administrator_access_available()))
        .map(|location| delete_admin_action(origin_tab, location));
    let reveal = blocker.map(delete_reveal_action);
    let has_retry = !retry.entries.is_empty();
    let retry = has_retry.then(|| delete_retry_action(origin_tab, retry.entries));
    if reveal.is_none() && retry.is_none() && admin.is_none() {
        error_dialog::show(app, Error::partial_failure(message));
    } else {
        let mut error = Error::delete_failure(message, retry, reveal).with_admin_retry(admin);
        if has_retry {
            error = error.for_tab(origin_tab);
        }
        error_dialog::show(app, error);
    }
    true
}

fn retryable_delete_entries(
    entries: Vec<FileEntry>,
    retryable_locations: &[Location],
) -> Vec<FileEntry> {
    entries
        .into_iter()
        .filter(|entry| retryable_locations.contains(&entry.location))
        .collect()
}

fn delete_retry_label(entries: &[FileEntry]) -> String {
    tr(match deletion_reach(entries) {
        Reach::Local => "Delete Permanently",
        Reach::Remote => "Delete without Trash",
    })
}

fn delete_retry_action(origin_tab: TabKey, entries: Vec<FileEntry>) -> ErrorAction {
    ErrorAction::new(delete_retry_label(&entries), move |app: &mut App, _| {
        if shell::tabs::tab_browser(app, origin_tab).is_none() {
            return;
        }
        crate::transfer::dock_foreground_if_backgroundable(app, origin_tab);
        let foreground_busy = shell::tabs::tab_browser(app, origin_tab)
            .is_some_and(|browser| browser.has_foreground_operation());
        if foreground_busy {
            error_dialog::show(
                app,
                Error::new(
                    tr("Another operation is active"),
                    tr(
                        "Finish or minimize that operation before retrying deletion. The failed items have not been deleted.",
                    ),
                ),
            );
            return;
        }
        super::show_for_tab(app, origin_tab, entries.clone(), Kind::TrashUnavailable);
    })
    .dangerous()
}

/// Retries the failed top-level folder through `admin://`. GVfs mounts that per client and asks
/// polkit while mounting, so the confirmation follows the mount.
fn delete_admin_action(origin_tab: TabKey, location: Location) -> ErrorAction {
    ErrorAction::new(tr("Delete as Administrator"), move |app: &mut App, _| {
        let entry = administrator_entry(&location);
        crate::open_failed::mount_then(app, location.clone(), move |app, _| {
            super::show_for_tab(app, origin_tab, vec![entry], Kind::Permanent);
        });
    })
}

fn administrator_retry_target(blocker: &DeleteBlocker, available: bool) -> Option<Location> {
    if !blocker.permission_denied || !available {
        return None;
    }
    Location::local(&blocker.root).as_administrator()
}

/// Only a nested failure offers the retry, so the failed root is a folder.
fn administrator_entry(location: &Location) -> FileEntry {
    let name = location.display_name();
    FileEntry {
        location: location.clone(),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name.clone(),
        kind: EntryKind::Directory,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: name.starts_with('.'),
        recent_uri: None,
    }
}

fn delete_reveal_action(blocker: DeleteBlocker) -> ErrorAction {
    let visible = reveal_label(&blocker);
    let accessible = reveal_accessible_label(&blocker);
    ErrorAction::new(visible, move |app: &mut App, _| {
        reveal_delete_blocker(app, blocker.clone());
    })
    .accessible_label(accessible)
}

fn reveal_delete_blocker(app: &App, blocker: DeleteBlocker) {
    let later = app.trash.later.clone();
    let generation = app.browser.navigation_generation();
    glib::MainContext::default().spawn_local(async move {
        let target = blocker.reveal_target().await;
        later.then(move |app: &mut App, tx: &mut Tx| {
            apply_reveal_target(app, generation, target, tx)
        });
    });
}

fn apply_reveal_target(
    app: &mut App,
    generation: u64,
    target: Option<(Location, Location)>,
    tx: &mut Tx,
) -> bool {
    if app.browser.navigation_generation() != generation {
        return false;
    }
    match target {
        Some((folder, item)) => {
            if let Some(depth) = app.browser.open_depth(&folder) {
                filter::clear_for_reveal(app, depth, tx);
            }
            app.browser.reveal_locations(folder, vec![item]);
            if let Some(view) = shell::view_focus(app) {
                tx.focus(view, false);
            }
        }
        None => error_dialog::show(
            app,
            Error::new(
                tr("Unable to open location"),
                tr("The item's location could not be verified."),
            ),
        ),
    }
    true
}

/// Maximum characters kept from a blocker's filename inside the "Show “…” in Folder" button.
const REVEAL_NAME_CHARS: usize = 36;

fn reveal_label(blocker: &DeleteBlocker) -> String {
    match blocker.child.file_name() {
        Some(name) if blocker.one_of_several => {
            let name = name.to_string_lossy();
            let display = elide_middle(&name, REVEAL_NAME_CHARS);
            rust_i18n::t!("Show “%{name}” in Folder", name = display).into_owned()
        }
        _ => tr("Show in Folder"),
    }
}

fn reveal_accessible_label(blocker: &DeleteBlocker) -> String {
    match blocker.child.file_name() {
        Some(name) if blocker.one_of_several => {
            let name = name.to_string_lossy();
            rust_i18n::t!("Show “%{name}” in Folder", name = name).into_owned()
        }
        _ => tr("Show in Folder"),
    }
}

#[cfg(test)]
mod tests;
