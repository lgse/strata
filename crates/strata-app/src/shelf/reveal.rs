// SPDX-License-Identifier: MIT

use gio::prelude::CancellableExt;
use rune::Tx;
use strata_components::{contract::EntryId, shelf_drawer::LIST_KEY};
use strata_fs::{
    adapters::probes::{self, SourceError},
    services::LoadHandle,
};

use super::{drawer, unavailable};
use crate::App;

#[cfg(test)]
mod tests;

/// A folder watch may have missed the replacement of a staged file.
pub(super) fn start(app: &mut App, id: EntryId) {
    let Some(item) = app.shelf.items.iter().find(|item| item.id == id) else {
        return;
    };
    let target = item.entry.location.clone();
    let check = app.shelf.refresh.begin_probe();
    let navigation = app.browser.navigation_generation();
    let later = app.shelf.later.downgrade();
    let cancel = gio::Cancellable::new();
    let worker = cancel.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        let answer = probes::sources(&[target], &worker)
            .await
            .pop()
            .unwrap_or(Err(SourceError::Cancelled));
        if let Some(later) = later.upgrade() {
            later.then(move |app, tx| {
                // A newer activation or a tab change can supersede an already queued reply.
                if worker.is_cancelled() {
                    return false;
                }
                app.shelf.revealing = None;
                let active = app.browser.navigation_generation() == navigation
                    && tx.focused() == Some(LIST_KEY)
                    && app.shelf.drawer.cursor() == Some(id);
                // A background refresh can supersede the metadata, but only a
                // change of user intent should cancel a verified navigation.
                let current = app.shelf.accept_probe(id, check);
                let found = current && answer.is_ok();
                if current {
                    app.shelf.apply_sources([(id, answer)].into());
                }
                if active {
                    finish(app, id, found, tx);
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

fn finish(app: &mut App, id: EntryId, found: bool, tx: &mut Tx) {
    let Some(item) = app.shelf.items.iter().find(|item| item.id == id) else {
        drawer::keep_keys(app, tx);
        return;
    };
    // A source admitted without stable identity remains available for inspection.
    if !item.verified && (!found || item.expected.verified()) {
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
