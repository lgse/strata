// SPDX-License-Identifier: MIT

use std::{collections::HashMap, time::Duration};

use rune::Tx;
use strata_components::{
    contract::EntryId,
    thumbnails::{Landed, Outcome, Request, ThumbnailStore, Ticket, ViewerId},
};
use strata_core::{
    file_activity,
    model::{Location, MetadataValue},
};
use strata_fs::services::MetadataUpdate;
use strata_preview::sandbox::{Cancellation, metadata::MediaMetadata};

use super::{Job, Made, Target, room, submit, target};
use crate::{App, slots::Later};

/// Requeues thumbnails stopped by a file operation when its fence lifts.
pub(crate) fn watch_operations(later: &Later<App>) -> file_activity::Subscription {
    let weak = later.downgrade();
    file_activity::observe(move |notice| {
        if !matches!(notice, file_activity::Notice::Lifted(_)) {
            return;
        }
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(|app: &mut App, tx: &mut Tx| {
            let store = app.window.thumbnails_mut();
            if store.stats().stopped == 0 {
                return false;
            }
            store.requeue_stopped();
            tx.wake_after(Duration::ZERO);
            false
        });
        crate::host::queues::wake_pending();
    })
}

/// What a view's own state and the window's store are, borrowed together.
pub(crate) type Parts = fn(&mut App) -> (&mut Viewer, &mut ThumbnailStore);

pub(crate) type Locate = fn(&App, EntryId) -> Option<(usize, usize)>;

pub(crate) struct Viewer {
    ids: Vec<ViewerId>,
    /// The requests out, each with the switch that stops its render.
    pub(super) pending: HashMap<Ticket, Cancellation>,
    later: Later<App>,
    locate: Locate,
}

/// A request sent to the pool: what its result is for.
struct Sent {
    ticket: Ticket,
    entry: EntryId,
    location: Location,
}

impl Viewer {
    pub(crate) fn new(later: Later<App>, locate: Locate) -> Self {
        Self {
            ids: Vec::new(),
            pending: HashMap::new(),
            later,
            locate,
        }
    }

    /// The view's viewer in the store, once it has one: the first [`Viewer::pump`] takes it.
    pub(crate) fn id(&self) -> Option<ViewerId> {
        self.ids.first().copied()
    }

    /// The store's viewer for the view's part `index` (Columns' column `index`).
    pub(crate) fn id_at(&self, index: usize) -> Option<ViewerId> {
        self.ids.get(index).copied()
    }

    pub(crate) fn fit(&mut self, store: &mut ThumbnailStore, count: usize) {
        let count = count.max(1);
        while self.ids.len() < count {
            self.ids.push(store.viewer());
        }
        while self.ids.len() > count {
            if let Some(id) = self.ids.pop() {
                store.drop_viewer(id);
            }
        }
    }

    pub(crate) fn pump(app: &mut App, parts: Parts, now: f64) {
        let (requests, locate) = {
            let (viewer, store) = parts(app);
            (viewer.take_requests(store, now), viewer.locate)
        };
        for request in requests {
            match resolve(app, locate, request.entry) {
                Some((location, target)) => {
                    let (viewer, _) = parts(app);
                    viewer.send(parts, request, (location, target));
                }
                None => {
                    let (_, store) = parts(app);
                    let _ = store.complete(request.ticket, Outcome::Failed, now);
                }
            }
        }
    }

    pub(super) fn take_requests(&mut self, store: &mut ThumbnailStore, now: f64) -> Vec<Request> {
        if self.ids.is_empty() {
            self.ids.push(store.viewer());
        }
        for ticket in store.take_cancelled() {
            if let Some(cancellation) = self.pending.remove(&ticket) {
                cancellation.cancel();
            }
        }
        std::iter::from_fn(|| store.pop(now)).take(room()).collect()
    }

    fn send(&mut self, parts: Parts, request: Request, (location, target): (Location, Target)) {
        let sent = Sent {
            ticket: request.ticket,
            entry: request.entry,
            location,
        };
        let cancellation = Cancellation::default();
        self.pending.insert(sent.ticket, cancellation.clone());
        let later = self.later.clone();
        submit(Job {
            target,
            edge: request.step.px(),
            cancellation,
            done: Box::new(move |made: Made| {
                later.then(move |app: &mut App, tx: &mut Tx| {
                    let (viewer, store) = parts(app);
                    let locate = viewer.locate;
                    if let Some(requeued) =
                        viewer.complete(store, (sent.ticket, made.outcome), tx.clock())
                    {
                        if requeued {
                            tx.wake_after(Duration::ZERO);
                        }
                        if let Some(metadata) = made.metadata {
                            publish(app, locate, &sent, &metadata);
                        }
                    }
                    false
                });
            }),
        });
    }

    fn complete(
        &mut self,
        store: &mut ThumbnailStore,
        (ticket, outcome): (Ticket, Outcome),
        now: f64,
    ) -> Option<bool> {
        self.pending.remove(&ticket)?;
        let landed = store.complete(ticket, outcome, now);
        let requeued = landed == Landed::Stopped && !file_activity::is_releasing();
        if requeued {
            store.requeue_stopped();
        }
        Some(requeued)
    }

    #[cfg(test)]
    pub(crate) fn finish(
        &mut self,
        store: &mut ThumbnailStore,
        result: (Ticket, Outcome),
        now: f64,
    ) -> bool {
        self.complete(store, result, now).is_some()
    }
}

/// The thumbnail target of entry `id`, through the browser or the active filter results.
fn resolve(app: &App, locate: Locate, id: EntryId) -> Option<(Location, Target)> {
    if let Some((depth, position)) = locate(app, id)
        && let Some(entry) = app.browser.entry_at(depth, position)
    {
        let resolved = target(&entry)?;
        return Some((entry.location, resolved));
    }
    let entry = crate::filter::entry(app, id)?;
    let resolved = target(entry)?;
    Some((entry.location.clone(), resolved))
}

fn publish(app: &App, locate: Locate, sent: &Sent, metadata: &MediaMetadata) {
    let Some((depth, position)) = locate(app, sent.entry) else {
        return;
    };
    let Some(entry) = app.browser.entry_at(depth, position) else {
        return;
    };
    if entry.location != sent.location {
        return;
    }
    let update = update_of(entry.location, metadata);
    app.browser
        .apply_thumbnail_metadata(depth, position, update);
}

fn update_of(location: Location, metadata: &MediaMetadata) -> MetadataUpdate {
    MetadataUpdate {
        location,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: metadata
            .dimensions
            .map_or(MetadataValue::Unknown, MetadataValue::Known),
        child_count: MetadataValue::Unknown,
        duration_seconds: metadata.duration.map_or(MetadataValue::Unknown, |seconds| {
            MetadataValue::Known(seconds.round() as u64)
        }),
        listable: MetadataValue::Unknown,
    }
}
