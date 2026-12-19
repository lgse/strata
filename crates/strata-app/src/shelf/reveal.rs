// SPDX-License-Identifier: MIT

use gio::prelude::CancellableExt;
use rune::Tx;
use strata_components::{contract::EntryId, shelf_drawer::LIST_KEY};
use strata_fs::{
    adapters::probes::{self, Source, SourceError},
    services::{LoadHandle, Proof},
};

use super::{drawer, take_out, unavailable};
use crate::App;

#[cfg(test)]
mod tests;

/// A folder watch may have missed the replacement of a staged file.
pub(super) fn start(app: &mut App, id: EntryId) {
    let Some(item) = app.shelf.items.iter().find(|item| item.id == id) else {
        return;
    };
    let target = item.entry.location.clone();
    let navigation = app.browser.navigation_generation();
    let later = app.shelf.later.downgrade();
    let cancel = gio::Cancellable::new();
    let worker = cancel.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        let answer = probes::sources(&[target], &worker).await.pop();
        if let Some(later) = later.upgrade() {
            later.then(move |app, tx| {
                // A newer activation or a tab change can supersede an already queued reply.
                if worker.is_cancelled() {
                    return false;
                }
                app.shelf.revealing = None;
                if app.browser.navigation_generation() == navigation
                    && tx.focused() == Some(LIST_KEY)
                    && app.shelf.drawer.cursor() == Some(id)
                {
                    finish(app, id, answer, tx);
                }
                true
            });
            crate::host::queues::wake_pending();
        }
    });
    let handle = LoadHandle::new(move || {
        cancel.cancel();
        task.abort();
    });
    app.shelf.revealing = Some((id, handle));
}

fn finish(app: &mut App, id: EntryId, answer: Option<Result<Source, SourceError>>, tx: &mut Tx) {
    let Some(item) = app.shelf.items.iter().find(|item| item.id == id) else {
        return;
    };
    let proof = match answer {
        Some(Ok(now)) => item.expected.proof(&now.expected),
        Some(Err(SourceError::Missing)) => Proof::Different,
        _ => return unavailable(app),
    };
    if proof == Proof::Different {
        take_out(app, &[id]);
        drawer::keep_keys(app, tx);
        return;
    }
    // A source admitted without stable identity remains available for inspection.
    if proof == Proof::Unproven && item.expected.verified() {
        return unavailable(app);
    }
    let target = item.entry.location.clone();
    if let Some(folder) = target.parent() {
        if let Some(depth) = app.browser.open_depth(&folder) {
            crate::filter::clear_for_reveal(app, depth, tx);
        }
        app.browser.reveal_locations(folder, vec![target]);
    }
}
