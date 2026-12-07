// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::Tx;
use strata_core::model::FileEntry;
use strata_fs::services::file_activity::{self, Notice};

use super::{Released, load, preview_target, session};
use crate::App;

pub(super) fn ensure_operations_watch(app: &mut App) {
    if app.preview.operations.is_some() {
        return;
    }
    let weak = app.preview.loader.later.downgrade();
    let subscription = file_activity::observe(move |notice| {
        let Some(later) = weak.upgrade() else {
            return;
        };
        match notice {
            Notice::Releasing(roots) => {
                let roots = roots.to_vec();
                later
                    .then(move |app: &mut App, tx: &mut Tx| release_for_operation(app, &roots, tx));
                crate::host::queues::wake_pending();
            }
            Notice::Lifted(_) => {
                later.then(resume_after_operation);
                crate::host::queues::wake_pending();
            }
            Notice::Ended(_) => {}
        }
    });
    app.preview.operations = Some(subscription);
}

fn release_for_operation(app: &mut App, roots: &[PathBuf], tx: &mut Tx) -> bool {
    let changing = app.preview.current.as_ref().is_some_and(|entry| {
        entry
            .local_thumbnail_path()
            .is_some_and(|path| roots.iter().any(|root| path.starts_with(root)))
    });
    if !changing {
        return false;
    }
    let depth = app.preview.current_depth;
    session::clear_target(app, tx);
    app.preview.released_from = Some(Released::Depth(depth));
    true
}

fn resume_after_operation(app: &mut App, tx: &mut Tx) -> bool {
    let Some(released) = app.preview.released_from.clone() else {
        return false;
    };
    match released {
        Released::Depth(depth) => resume_released_depth(app, depth, tx),
        Released::Entry { entry, depth } => resume_released_entry(app, *entry, depth, tx),
    }
}

fn resume_released_depth(app: &mut App, depth: Option<usize>, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        app.preview.released_from = None;
        return false;
    }
    let depth = depth.or_else(|| app.browser.active_depth());
    let entry = depth
        .and_then(|d| app.browser.cursor_entry(d))
        .and_then(|entry| preview_target(Some(entry)));
    if entry
        .as_ref()
        .and_then(FileEntry::local_thumbnail_path)
        .is_some_and(file_activity::is_changing)
    {
        return false;
    }
    app.preview.released_from = None;
    if let Some(entry) = entry {
        session::show_after_focus_change(app, entry, depth, tx);
        tx.wake_after(std::time::Duration::ZERO);
        return true;
    }
    false
}

fn resume_released_entry(
    app: &mut App,
    entry: FileEntry,
    depth: Option<usize>,
    tx: &mut Tx,
) -> bool {
    let still_target = app.preview.enabled
        && app
            .preview
            .current
            .as_ref()
            .is_some_and(|current| current.location == entry.location);
    if !still_target {
        app.preview.released_from = None;
        return false;
    }
    if entry
        .local_thumbnail_path()
        .is_some_and(file_activity::is_changing)
    {
        return false;
    }
    app.preview.released_from = None;
    if app.preview.drawer.is_open() {
        load::reload_keeping_view(app, entry);
    } else {
        session::show(app, entry, depth, tx);
    }
    tx.wake_after(std::time::Duration::ZERO);
    true
}
